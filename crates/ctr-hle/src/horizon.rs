//! The high-level console: a process, the kernel that serves it, and the
//! clock they share.
//!
//! Time is counted in ARM11 cycles, as on the low-level machine. The thread
//! the kernel picks runs for a quantum, then the events that fell due are
//! delivered; when no thread can run, time jumps to the next event. Nothing
//! depends on the host, so a run repeats exactly.

use crate::config;
use crate::ipc::{self, Reply, Request};
use crate::kernel::{Handle, Kernel, Object, ThreadId, INVALID_HANDLE};
use crate::loader::{self, Program};
use crate::memory::{AddressSpace, BusState, HleBus, Perm, PAGE, STACK_TOP, TLS_BASE, TLS_LEN};
use crate::result::{self, ResultCode};
use crate::service::{self, Service, Stub, Vacant};
use crate::svc::{self, Outcome};
use arm_core::{Arch, Cpu, HostTrap, HostTrapKind};
use ctr_core::bus::PhysMem;
use ctr_core::clock::{ARM11_HZ, FRAME_CYCLES};
use ctr_core::ctr::{BOTTOM_SCREEN, TOP_SCREEN};
use ctr_core::gpu::GpuExt;
use ctr_core::sched::Queue;
use emu_core::video::Frame;
use emu_core::{Button, Screen, Storage, System, Window};
use std::collections::{BTreeMap, BTreeSet};

/// ARM11 cycles a thread runs before due events are delivered. Coarser than
/// the low-level machine's, which has three processors to keep in step.
pub const QUANTUM: u64 = 1024;
/// The circle pad's reach in the HID module's units (3dbrew, "HID Shared
/// Memory").
const CIRCLE_PAD_RANGE: i32 = 0x9C;

/// Where the framebuffers lie in VRAM until a program sets its own: the
/// addresses a chainloader uses (see `ctr_core::boot`).
const DEFAULT_FRAMEBUFFERS: [u32; 2] = [0x1830_0000, 0x1834_6500];
/// Lines of log kept; a program that floods it loses the oldest.
const LOG_LINES: usize = 1000;
/// Threads whose thread-local storage fits the pages set aside for it.
const MAX_THREADS: u32 = 8 * (PAGE / TLS_LEN);
/// Where the kernel puts shared memory a process maps without saying where.
const SHARED_BASE: u32 = 0x1000_0000;

/// What the clock delivers.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum HleEvent {
    /// The display controllers reach the end of a frame.
    VBlank,
    /// A thread's sleep or timeout is over.
    ThreadWake(u32),
    /// A timer object fires.
    Timer(u32),
    /// A service's own event: its index and a tag of its choosing.
    Service(u32, u32),
}

/// A thread's processor state as the kernel starts it: user mode at `entry`
/// on the stack `sp`, with the VFP enabled (the kernel switches VFP state
/// lazily, so to a thread it is always there) and FPSCR at flush-to-zero,
/// default NaN and rounding towards zero, as Citra sets it.
pub fn thread_cpu(entry: u32, sp: u32) -> Cpu {
    let mut cpu = Cpu::new_user(Arch::V6k, entry, sp);
    let vfp = cpu.vfp_mut();
    vfp.fpexc = 1 << 30;
    vfp.fpscr = 0x03C0_0000;
    cpu
}

/// Nanoseconds as ARM11 cycles, rounded down.
pub fn cycles_of(nanoseconds: u64) -> u64 {
    (nanoseconds as u128 * ARM11_HZ as u128 / 1_000_000_000) as u64
}

/// The process's memory and the bookkeeping of what it has asked for.
pub struct Process {
    pub space: AddressSpace,
    /// Where the linear heap starts in the process, and how much of it the
    /// process has.
    pub linear_base: u32,
    pub linear_len: u32,
    /// How much ordinary heap is mapped from `HEAP_BASE`.
    pub heap_len: u32,
    /// Thread-local storage areas handed out.
    tls_used: u32,
    /// The next address for shared memory mapped where the kernel likes.
    next_shared: u32,
}

impl Process {
    /// Thread-local storage for one more thread.
    pub fn allocate_tls(&mut self, mem: &mut PhysMem) -> Option<u32> {
        if self.tls_used == MAX_THREADS {
            return None;
        }
        let addr = TLS_BASE + self.tls_used * TLS_LEN;
        if addr.is_multiple_of(PAGE) {
            self.space.allocate(addr, PAGE, Perm::RW)?;
        }
        self.space.write_bytes(mem, addr, &[0; TLS_LEN as usize])?;
        self.tls_used += 1;
        Some(addr)
    }

    /// An address for `len` bytes of shared memory the process did not place.
    pub fn place_shared(&mut self, len: u32) -> u32 {
        let addr = self.next_shared;
        // A page of nothing between blocks.
        self.next_shared += len.div_ceil(PAGE) * PAGE + PAGE;
        addr
    }
}

pub struct Horizon {
    pub mem: PhysMem,
    pub process: Process,
    pub kernel: Kernel,
    pub cpu: Cpu,
    pub gpu: GpuExt,
    pub clock: Queue<HleEvent>,
    /// The thread whose registers are in `cpu`.
    loaded: Option<ThreadId>,
    bus_state: BusState,
    /// `HID_PAD` as the hardware has it: a clear bit is a pressed button.
    pub pad: u16,
    /// The circle pad as the HID module reports it, about -0x9C to 0x9C on
    /// each axis, right and up positive.
    pub circle_pad: (i16, i16),
    /// The touched point of the bottom screen, in pixels.
    pub touch: Option<(u16, u16)>,
    /// The motion sensors' raw readings.
    pub motion: emu_core::Motion,
    title: String,
    info: String,
    pub program_id: u64,
    /// The size of the program's save data, from its exheader.
    pub save_size: u64,
    /// Its saved files: save data, extra data, the SD card.
    pub saves: crate::memfs::Store,
    /// The image the program came from, read as it asks.
    pub media: Box<dyn Storage>,
    /// Its RomFS on `media`: IVFC level 3, the file system proper.
    pub romfs: Option<Window>,
    /// Its ExeFS on `media`.
    pub exefs: Option<Window>,
    /// Debug output of the program and the kernel's own remarks.
    pub log: Vec<String>,
    /// Why the process was stopped, if the kernel had to stop it.
    pub fatal: Option<String>,
    /// The services, by the index a session names.
    pub services: Vec<Box<dyn Service>>,
    registry: BTreeMap<String, usize>,
    /// Requests no service could answer, each reported once.
    reported: BTreeSet<(String, u16)>,
    /// Stop the process at the first request no service can answer, rather
    /// than answering it with success and zeros.
    pub strict: bool,
    /// A word to watch while debugging: each change is logged with the
    /// instruction and thread that made it. Costs a read per instruction.
    pub watch: Option<(u32, u32)>,
    /// What to log, by area (`crate::trace`).
    pub trace: u32,
    /// Sound made since the frontend last took it.
    pub audio: emu_core::audio::AudioBuffer,
}

impl Horizon {
    /// A console running the 3DSX executable in `image`.
    pub fn from_3dsx(image: &[u8]) -> Result<Self, String> {
        let program = loader::from_3dsx(image)?;
        Horizon::boot(program, Box::new(image.to_vec()))
    }

    /// A console running the game in `media`: a card image or a program
    /// content, read where it lies as the game asks.
    pub fn from_media(mut media: Box<dyn Storage>) -> Result<Self, String> {
        let program = loader::from_media(&mut *media)?;
        Horizon::boot(program, media)
    }

    fn boot(program: Program, media: Box<dyn Storage>) -> Result<Self, String> {
        let mut mem = PhysMem::new();
        let mut space = AddressSpace::new(program.app_memory);
        let out_of_memory = || "the program does not fit in memory".to_string();
        for (addr, bytes, perm) in &program.segments {
            if bytes.is_empty() {
                continue;
            }
            space
                .allocate(*addr, bytes.len() as u32, *perm)
                .ok_or_else(out_of_memory)?;
            space
                .write_bytes(&mut mem, *addr, bytes)
                .ok_or_else(out_of_memory)?;
        }
        let stack = program.stack_size.div_ceil(PAGE) * PAGE;
        space
            .allocate(STACK_TOP - stack, stack, Perm::RW)
            .ok_or_else(out_of_memory)?;
        // The two pages every process can read.
        let pages = [
            (
                config::CONFIG_MEMORY,
                config::config_memory(program.system_mode, program.app_memory),
            ),
            (config::SHARED_PAGE, config::shared_page(0)),
        ];
        for (va, page) in pages {
            let pa = space
                .allocate(va, PAGE, Perm::R)
                .ok_or_else(out_of_memory)?;
            mem.slice_mut(pa, PAGE as usize)
                .ok_or_else(out_of_memory)?
                .copy_from_slice(&page);
        }
        let mut process = Process {
            space,
            linear_base: program.linear_base,
            linear_len: 0,
            heap_len: 0,
            tls_used: 0,
            next_shared: SHARED_BASE,
        };
        let tls = process.allocate_tls(&mut mem).ok_or_else(out_of_memory)?;

        let mut gpu = GpuExt::new();
        gpu.pdc[0].init_rgb8(DEFAULT_FRAMEBUFFERS[0], DEFAULT_FRAMEBUFFERS[0]);
        gpu.pdc[1].init_rgb8(DEFAULT_FRAMEBUFFERS[1], DEFAULT_FRAMEBUFFERS[1]);

        let cpu = thread_cpu(program.entry, STACK_TOP);
        let mut kernel = Kernel::new();
        kernel.create(Object::Process);
        kernel.spawn(cpu.save_context(), program.priority, 0, tls);

        let mut clock = Queue::new();
        clock.schedule(FRAME_CYCLES as u64, HleEvent::VBlank);
        let mut console = Horizon {
            mem,
            process,
            kernel,
            cpu,
            gpu,
            clock,
            loaded: None,
            bus_state: BusState::default(),
            pad: 0x0FFF,
            circle_pad: (0, 0),
            touch: None,
            motion: emu_core::Motion::default(),
            title: program.title,
            info: program.info,
            program_id: program.program_id,
            save_size: program.save_size,
            saves: crate::memfs::Store::default(),
            media,
            romfs: program.romfs,
            exefs: program.exefs,
            log: Vec::new(),
            fatal: None,
            services: Vec::new(),
            registry: BTreeMap::new(),
            reported: BTreeSet::new(),
            strict: false,
            watch: None,
            trace: 0,
            audio: emu_core::audio::AudioBuffer::new(),
        };
        console.reschedule();
        Ok(console)
    }

    /// The console as a frontend drives it, for an image held in memory.
    pub fn system(image: Vec<u8>) -> Result<Box<dyn System>, String> {
        Ok(Box::new(match ctr_fs::ImageKind::detect(&image) {
            Some(ctr_fs::ImageKind::ThreeDsx) => Horizon::from_3dsx(&image)?,
            _ => Horizon::from_media(Box::new(image))?,
        }))
    }

    /// The console for a game image read where it lies.
    pub fn system_from_media(media: Box<dyn Storage>) -> Result<Box<dyn System>, String> {
        Ok(Box::new(Horizon::from_media(media)?))
    }

    pub fn note(&mut self, line: String) {
        if self.log.len() == LOG_LINES {
            self.log.remove(0);
        }
        self.log.push(line);
    }

    /// Stop the process for good, saying why.
    pub fn stop(&mut self, why: String) {
        self.note(format!("fatal: {why}"));
        self.fatal.get_or_insert(why);
        for thread in &mut self.kernel.threads {
            thread.state = crate::kernel::State::Dead;
        }
    }

    fn register(&mut self, name: &str, service: Box<dyn Service>) -> usize {
        self.services.push(service);
        let index = self.services.len() - 1;
        self.registry.insert(name.to_string(), index);
        index
    }

    /// Install `service` under `name`, replacing whatever answered there
    /// before (for example a DSP backend chosen by the frontend). Later
    /// connections and scheduled events reach the new service.
    pub fn install_service(&mut self, name: &str, service: Box<dyn Service>) {
        let key = service::canonical(name);
        match self.registry.get(key) {
            Some(&index) => {
                self.services[index] = service;
            }
            None => {
                self.register(key, service);
            }
        }
    }

    fn session(&mut self, service: usize, object: u32) -> Handle {
        self.kernel
            .create_handle(Object::Session { service, object })
    }

    /// Service commands no implemented service answered, each reported once,
    /// as (service, command header).
    pub fn unhandled_commands(&self) -> Vec<(&str, u16)> {
        self.reported
            .iter()
            .map(|(service, command)| (service.as_str(), *command))
            .collect()
    }

    /// A session with the service called `name`, what `srv:GetServiceHandle`
    /// hands out. A service nobody has written is a stub.
    pub fn connect_service(&mut self, name: &str) -> Handle {
        let key = service::canonical(name);
        let index = match self.registry.get(key) {
            Some(&index) => index,
            None => {
                let service = service::standard(key).unwrap_or_else(|| {
                    Box::new(Stub {
                        name: name.to_string(),
                    })
                });
                self.register(key, service)
            }
        };
        self.session(index, 0)
    }

    /// A session with a named port: `srv:` or `err:f`.
    pub fn connect_port(&mut self, name: &str) -> Option<Handle> {
        let key = format!("port {name}");
        let index = match self.registry.get(&key) {
            Some(&index) => index,
            None => {
                let port = service::port(name)?;
                self.register(&key, port)
            }
        };
        Some(self.session(index, 0))
    }

    /// A new session leading to `object` of the service answering now, for
    /// a service that hands out sessions of its own.
    pub fn sub_session(&mut self, service: &str, object: u32) -> Handle {
        let index = self.registry[service];
        self.session(index, object)
    }

    /// The answer to a request no service can give: success and zeros, once
    /// noted; or, on a strict console, the end of the process.
    pub fn unhandled(&mut self, service: &str, request: &Request) -> Reply {
        let key = (service.to_string(), request.command());
        if self.reported.insert(key) {
            let words: Vec<String> = request.words.iter().map(|w| format!("{w:#x}")).collect();
            self.note(format!(
                "{service} command {:#06x} is not implemented ({})",
                request.command(),
                words.join(" ")
            ));
        }
        if self.strict {
            self.stop(format!(
                "{service} command {:#06x} is not implemented",
                request.command()
            ));
        }
        Reply::new(request.command(), result::SUCCESS).words(&[0; 8])
    }

    /// `SendSyncRequest`: the calling thread's command buffer goes to the
    /// service behind `handle` and the reply comes back in its place.
    pub fn send_request(&mut self, handle: Handle) -> ResultCode {
        let Some(&Object::Session { service, object }) = self.kernel.object(handle) else {
            return INVALID_HANDLE;
        };
        let Some(current) = self.kernel.current else {
            return INVALID_HANDLE;
        };
        let buffer = self.kernel.threads[current].tls + ipc::COMMAND_BUFFER;
        let space = &self.process.space;
        let header = space.read32(&self.mem, buffer).unwrap_or(0);
        let len = Request::len_of(header).min(ipc::MAX_WORDS);
        let words = (0..len as u32)
            .map(|n| space.read32(&self.mem, buffer + n * 4).unwrap_or(0))
            .collect();
        let request = Request { words };

        let mut answering = std::mem::replace(&mut self.services[service], Box::new(Vacant));
        let reply = answering.call(self, object, &request);
        if self.trace & crate::trace::IPC != 0 {
            let words: Vec<String> = request.words.iter().map(|w| format!("{w:x}")).collect();
            let line = format!(
                "ipc: thread {current} {} [{}] -> {:#x}",
                answering.name(),
                words.join(" "),
                reply.result()
            );
            self.note(line);
        }
        self.services[service] = answering;

        for (n, word) in reply.encode().into_iter().enumerate() {
            self.process
                .space
                .write32(&mut self.mem, buffer + n as u32 * 4, word);
        }
        result::SUCCESS
    }

    /// The ExeFS file called `name`, on the medium.
    pub fn exefs_file(&mut self, name: &str) -> Option<Window> {
        let exefs = self.exefs?;
        let header = exefs
            .read_vec(&mut *self.media, 0, ctr_fs::ncch::HEADER_LEN)
            .ok()?;
        let file = ctr_fs::ncch::exefs_files(&header)
            .ok()?
            .into_iter()
            .find(|f| f.name == name)?;
        exefs.sub(file.offset as u64, file.size as u64)
    }

    /// Deliver `tag` to the service registered as `name` after `delay`
    /// cycles, through its `event`.
    pub fn schedule_service(&mut self, name: &str, delay: u64, tag: u32) {
        if let Some(&index) = self.registry.get(name) {
            let at = self.clock.now() + delay;
            self.clock
                .schedule(at, HleEvent::Service(index as u32, tag));
        }
    }

    /// Deliver `tag` to the service registered as `name` now, if it is.
    pub fn notify_service(&mut self, name: &str, tag: u32) {
        if let Some(&index) = self.registry.get(name) {
            self.deliver(index, tag);
        }
    }

    fn deliver(&mut self, index: usize, tag: u32) {
        let mut service = std::mem::replace(&mut self.services[index], Box::new(Vacant));
        service.event(self, tag);
        self.services[index] = service;
    }

    /// A zeroed block of `len` bytes of the system region that a service
    /// shares with the application, which may map it read/write: its handle
    /// and physical address.
    pub fn system_block(&mut self, len: u32) -> Option<(Handle, u32)> {
        let pa = self.process.space.fcram.take_system(len)?;
        self.mem.slice_mut(pa, len as usize)?.fill(0);
        let handle = self.kernel.create_handle(Object::SharedMemory {
            pages: (0..len / PAGE).map(|n| pa + n * PAGE).collect(),
            other_perm: 3,
        });
        Some((handle, pa))
    }

    /// Static buffer `id` of the calling thread, as it described it at
    /// thread-local storage + 0x180: its address and length.
    pub fn static_buffer(&self, id: u32) -> (u32, u32) {
        let Some(current) = self.kernel.current else {
            return (0, 0);
        };
        let at = self.kernel.threads[current].tls + ipc::STATIC_BUFFERS + id * 8;
        let space = &self.process.space;
        let descriptor = space.read32(&self.mem, at).unwrap_or(0);
        let addr = space.read32(&self.mem, at + 4).unwrap_or(0);
        (addr, ipc::static_buffer(descriptor).unwrap_or(0))
    }

    /// The names of the services and ports sessions have been opened to.
    pub fn service_names(&self) -> Vec<String> {
        self.registry.keys().cloned().collect()
    }

    /// Register `n` of the thread making a supervisor call.
    pub fn reg(&self, n: usize) -> u32 {
        self.cpu.reg(n)
    }

    /// Whether any thread is alive.
    pub fn running(&self) -> bool {
        !self.kernel.all_dead()
    }

    /// Let the kernel choose who runs, and move registers accordingly. The
    /// outgoing thread's registers are saved even if it is about to block:
    /// whatever ends its wait writes the results there.
    fn reschedule(&mut self) {
        self.arm_timeouts();
        let next = self.kernel.pick();
        if next == self.loaded {
            return;
        }
        if let Some(out) = self.loaded {
            self.kernel.threads[out].context = self.cpu.save_context();
        }
        self.bus_state.clear_exclusive(0);
        self.kernel.switch_to(next);
        if let Some(next) = next {
            self.cpu.load_context(&self.kernel.threads[next].context);
        }
        self.loaded = next;
    }

    /// The kernel asks for timeouts; the clock is here.
    fn arm_timeouts(&mut self) {
        for (thread, timeout) in std::mem::take(&mut self.kernel.timeouts) {
            let event = HleEvent::ThreadWake(thread as u32);
            match timeout {
                Some(ns) => self
                    .clock
                    .schedule(self.clock.now() + cycles_of(ns).max(1), event),
                None => self.clock.cancel(event),
            }
        }
    }

    fn handle_trap(&mut self, trap: HostTrap) {
        match trap.kind {
            HostTrapKind::Supervisor(number) => {
                // The call's results go where a blocked thread's would: into
                // the saved registers, which are loaded again below.
                let Some(current) = self.loaded else {
                    return;
                };
                self.kernel.threads[current].context = self.cpu.save_context();
                // GetSystemTick, SleepThread and the waits are left out of
                // the trace: programs poll with them.
                let traced = self.trace & crate::trace::SVC != 0
                    && !matches!(number, 0x0A | 0x22 | 0x24 | 0x25 | 0x28 | 0x32);
                let args: [u32; 5] = std::array::from_fn(|n| self.cpu.reg(n));
                match svc::call(self, number) {
                    Outcome::Done => {}
                    Outcome::Unknown => {
                        let regs: Vec<String> =
                            (0..4).map(|r| format!("{:#x}", self.cpu.reg(r))).collect();
                        self.stop(format!(
                            "supervisor call {number:#04x} at {:#010x} is not implemented \
                             (r0-r3: {})",
                            trap.pc,
                            regs.join(", ")
                        ));
                    }
                }
                if traced {
                    let out = &self.kernel.threads[current].context.r;
                    let line = format!(
                        "svc {number:#04x} at {:#010x}, thread {current}: {args:x?} -> {:x?}",
                        trap.pc,
                        &out[..3]
                    );
                    self.note(line);
                }
                self.cpu.load_context(&self.kernel.threads[current].context);
                self.reschedule();
            }
            kind => {
                let fault = self.bus_state.fault_address;
                self.stop(format!(
                    "{kind:?} at {:#010x} (last faulting address {fault:#010x}, lr {:#010x})",
                    trap.pc,
                    self.cpu.reg(14)
                ));
                self.reschedule();
            }
        }
    }

    /// Run the chosen thread for a quantum, or let the time pass if none can
    /// run, then deliver what fell due.
    fn quantum(&mut self) {
        let end = self.clock.now() + QUANTUM;
        while let Some(thread) = self.loaded {
            if self.clock.now() >= end {
                break;
            }
            let mut bus = HleBus {
                space: &self.process.space,
                mem: &mut self.mem,
                state: &mut self.bus_state,
                core: 0,
                tls: self.kernel.threads[thread].tls,
            };
            let pc = self.cpu.reg(15);
            let cycles = self.cpu.step(&mut bus);
            self.clock.advance(cycles as u64);
            if let Some(trap) = self.cpu.take_trap() {
                self.handle_trap(trap);
            }
            if let Some((addr, old)) = self.watch {
                let now = self.process.space.read32(&self.mem, addr).unwrap_or(old);
                if now != old {
                    self.watch = Some((addr, now));
                    self.note(format!(
                        "watch {addr:#010x}: {old:#x} -> {now:#x} at pc {pc:#010x}, thread {thread}, lr {:#010x}",
                        self.cpu.reg(14)
                    ));
                }
            }
        }
        if self.clock.now() < end {
            self.clock.set_now(end);
        }
        while let Some((at, event)) = self.clock.pop_due() {
            match event {
                HleEvent::VBlank => {
                    for index in 0..self.services.len() {
                        let mut service =
                            std::mem::replace(&mut self.services[index], Box::new(Vacant));
                        service.vblank(self);
                        self.services[index] = service;
                    }
                    if let Some(page) = self
                        .process
                        .space
                        .v2p(config::SHARED_PAGE)
                        .and_then(|pa| self.mem.slice_mut(pa, PAGE as usize))
                    {
                        config::update_clock(page, at);
                    }
                    self.clock
                        .schedule(at + FRAME_CYCLES as u64, HleEvent::VBlank);
                }
                HleEvent::ThreadWake(thread) => self.kernel.timed_out(thread as usize),
                HleEvent::Service(index, tag) => self.deliver(index as usize, tag),
                HleEvent::Timer(object) => {
                    let object = object as usize;
                    self.kernel.signal(object);
                    if let Some(Object::Timer { interval, .. }) = self.kernel.objects.get(object) {
                        if *interval != 0 {
                            self.clock
                                .schedule(at + *interval, HleEvent::Timer(object as u32));
                        }
                    }
                }
            }
        }
        self.reschedule();
    }

    fn pad_bit(button: Button) -> Option<u16> {
        Some(match button {
            Button::A => 1 << 0,
            Button::B => 1 << 1,
            Button::Select => 1 << 2,
            Button::Start => 1 << 3,
            Button::Right => 1 << 4,
            Button::Left => 1 << 5,
            Button::Up => 1 << 6,
            Button::Down => 1 << 7,
            Button::R => 1 << 8,
            Button::L => 1 << 9,
            Button::X => 1 << 10,
            Button::Y => 1 << 11,
            Button::ZL | Button::ZR => return None,
        })
    }

    /// The buttons held, a set bit for each (the sense of `hid:USER`).
    pub fn pad_held(&self) -> u32 {
        (!self.pad & 0x0FFF) as u32
    }
}

impl System for Horizon {
    fn name(&self) -> &'static str {
        "3ds"
    }

    fn info(&self) -> String {
        self.info.clone()
    }

    fn title(&self) -> String {
        self.title.clone()
    }

    fn screen(&self) -> Screen {
        TOP_SCREEN
    }

    fn screens(&self) -> Vec<Screen> {
        vec![TOP_SCREEN, BOTTOM_SCREEN]
    }

    fn frame_rate(&self) -> f64 {
        ARM11_HZ as f64 / FRAME_CYCLES as f64
    }

    fn reset(&mut self) {}

    fn press(&mut self, button: Button) {
        if let Some(bit) = Horizon::pad_bit(button) {
            self.pad &= !bit;
        }
    }

    fn release(&mut self, button: Button) {
        if let Some(bit) = Horizon::pad_bit(button) {
            self.pad |= bit;
        }
    }

    fn set_axis(&mut self, axis: emu_core::Axis, x: i16, y: i16) {
        if axis == emu_core::Axis::CirclePad {
            let scale = |v: i16| (v as i32 * CIRCLE_PAD_RANGE / i16::MAX as i32) as i16;
            self.circle_pad = (scale(x), scale(y));
        }
    }

    fn set_motion(&mut self, motion: emu_core::Motion) {
        self.motion = motion;
    }

    fn set_touch(&mut self, point: Option<(u16, u16)>) {
        self.touch = point.map(|(x, y)| (x.min(319), y.min(239)));
    }

    fn step(&mut self) -> u32 {
        let start = self.clock.now();
        if self.loaded.is_none() {
            // Nothing can run: go to the quantum that holds the next event,
            // but never past the end of the frame, so the frontend keeps its
            // pace.
            let horizon = (start / FRAME_CYCLES as u64 + 1) * FRAME_CYCLES as u64;
            let wake = self
                .clock
                .next_due()
                .map_or(horizon, |due| due.min(horizon));
            self.clock
                .set_now(start + wake.saturating_sub(start) / QUANTUM * QUANTUM);
        }
        self.quantum();
        (self.clock.now() - start) as u32
    }

    fn frame_cycles(&self) -> u32 {
        FRAME_CYCLES
    }

    /// Run to the next frame boundary of the clock. Counting the cycles of
    /// the steps instead would drift: a step ends on a quantum, not on the
    /// boundary.
    fn run_frame(&mut self) {
        let end = (self.clock.now() / FRAME_CYCLES as u64 + 1) * FRAME_CYCLES as u64;
        while self.clock.now() < end {
            self.step();
        }
    }

    fn frame(&self) -> Frame {
        self.gpu.pdc[0].frame(&self.mem)
    }

    fn frame_at(&self, index: usize) -> Frame {
        self.gpu.pdc[index.min(1)].frame(&self.mem)
    }

    fn audio_rate(&self) -> u32 {
        32_728
    }

    fn take_audio(&mut self) -> emu_core::audio::AudioBuffer {
        std::mem::take(&mut self.audio)
    }

    /// A card title has save data; homebrew has saves once it writes any.
    fn battery_backed(&self) -> bool {
        self.save_size > 0 || !self.saves.is_empty()
    }

    /// The saved files, or nothing if the program never saved.
    fn save_data(&self) -> Vec<u8> {
        if self.saves.is_empty() {
            return Vec::new();
        }
        self.saves.encode()
    }

    fn load_data(&mut self, data: &[u8]) {
        if let Some(store) = crate::memfs::Store::decode(data) {
            self.saves = store;
        }
    }

    fn sram_changed(&mut self) -> bool {
        self.saves.take_dirty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::HEAP_BASE;
    use ctr_fs::threedsx::build;

    fn program(code: &[u32], tail: &[u8]) -> Vec<u8> {
        let mut bytes: Vec<u8> = code.iter().flat_map(|w| w.to_le_bytes()).collect();
        bytes.extend_from_slice(tail);
        build([&bytes, &[], &[]], 0, &Default::default())
    }

    /// Paints the first pixel of the top framebuffer, grows its heap, sleeps
    /// a millisecond, notes the time, says hello and exits.
    fn hello() -> Vec<u8> {
        program(
            &[
                0xE59F_0048, // ldr  r0, =0x1F300000   the top framebuffer
                0xE3A0_10FF, // mov  r1, #0xFF
                0xE5C0_1002, // strb r1, [r0, #2]      red is the third byte
                0xE3A0_0003, // mov  r0, #3            commit
                0xE3A0_1302, // mov  r1, #0x08000000
                0xE3A0_2000, // mov  r2, #0
                0xE3A0_3A01, // mov  r3, #0x1000
                0xE3A0_4003, // mov  r4, #3            read and write
                0xEF00_0001, // svc  0x01              ControlMemory
                0xE581_1000, // str  r1, [r1]
                0xE59F_0024, // ldr  r0, =1000000
                0xE3A0_1000, // mov  r1, #0
                0xEF00_000A, // svc  0x0A              SleepThread
                0xEF00_0028, // svc  0x28              GetSystemTick
                0xE3A0_2302, // mov  r2, #0x08000000
                0xE582_0004, // str  r0, [r2, #4]
                0xE28F_0010, // adr  r0, message
                0xE3A0_1005, // mov  r1, #5
                0xEF00_003D, // svc  0x3D              OutputDebugString
                0xEF00_0003, // svc  0x03              ExitProcess
                0x1F30_0000,
                1_000_000,
            ],
            b"hello",
        )
    }

    #[test]
    fn a_program_paints_allocates_sleeps_and_exits() {
        let mut console = Horizon::from_3dsx(&hello()).unwrap();
        console.run_frame();
        assert_eq!(console.fatal, None, "{:?}", console.log);
        assert!(!console.running());
        assert_eq!(console.log, ["debug: hello", "the process exited"]);

        // The framebuffer runs up the first column, so its first pixel is
        // the bottom left one.
        let frame = console.frame();
        let rgb = frame.rgb.as_ref().unwrap();
        let at = 239 * 400 * 3;
        assert_eq!(rgb[at..at + 3], [0xFF, 0, 0]);
        assert_eq!(rgb.iter().filter(|&&b| b != 0).count(), 1);

        let space = &console.process.space;
        assert_eq!(space.read32(&console.mem, HEAP_BASE), Some(HEAP_BASE));
        // A millisecond is 268,111 cycles, and the thread wakes at the end
        // of the quantum that holds that moment.
        let tick = space.read32(&console.mem, HEAP_BASE + 4).unwrap() as u64;
        assert!((268_111..268_111 + 2 * QUANTUM).contains(&tick), "{tick}");
    }

    #[test]
    fn a_traced_console_notes_its_supervisor_calls() {
        let mut console = Horizon::from_3dsx(&hello()).unwrap();
        console.trace = crate::trace::SVC;
        console.run_frame();
        let calls: Vec<&String> = console
            .log
            .iter()
            .filter(|l| l.starts_with("svc"))
            .collect();
        // ControlMemory, OutputDebugString and ExitProcess; the sleep and
        // the tick are left out.
        assert_eq!(calls.len(), 3, "{calls:?}");
        assert!(
            calls[0].contains("svc 0x01") && calls[0].contains("-> [0, 8000000"),
            "{}",
            calls[0]
        );
    }

    #[test]
    fn a_second_thread_runs_when_the_first_waits_for_it() {
        // The main thread starts a less urgent one and joins it; the child
        // speaks first because the parent only then gets to go on.
        let image = program(
            &[
                0xE3A0_0031, // mov  r0, #0x31         priority
                0xE28F_102C, // adr  r1, child
                0xE3A0_2000, // mov  r2, #0            argument
                0xE59F_3034, // ldr  r3, =0x0FFFE000   its stack
                0xE3E0_4001, // mvn  r4, #1            default processor
                0xEF00_0008, // svc  0x08              CreateThread
                0xE1A0_0001, // mov  r0, r1            the handle
                0xE3E0_2000, // mvn  r2, #0            wait for ever
                0xE3E0_3000, // mvn  r3, #0
                0xEF00_0024, // svc  0x24              WaitSynchronization1
                0xE28F_001C, // adr  r0, "main"
                0xE3A0_1004, // mov  r1, #4
                0xEF00_003D, // svc  0x3D
                0xEF00_0003, // svc  0x03              ExitProcess
                0xE28F_0010, // child: adr r0, "child"
                0xE3A0_1005, // mov  r1, #5
                0xEF00_003D, // svc  0x3D
                0xEF00_0009, // svc  0x09              ExitThread
                0x0FFF_E000,
            ],
            b"mainchild",
        );
        let mut console = Horizon::from_3dsx(&image).unwrap();
        console.run_frame();
        assert_eq!(console.fatal, None, "{:?}", console.log);
        assert_eq!(
            console.log,
            ["debug: child", "debug: main", "the process exited"]
        );
        assert_eq!(console.kernel.threads.len(), 2);
        assert_ne!(
            console.kernel.threads[0].tls, console.kernel.threads[1].tls,
            "each thread has its own thread-local storage"
        );
    }

    #[test]
    fn time_passes_at_frame_pace_once_the_process_is_gone() {
        let mut console = Horizon::from_3dsx(&hello()).unwrap();
        for _ in 0..3 {
            console.run_frame();
        }
        assert_eq!(console.clock.now() / FRAME_CYCLES as u64, 3);
        assert_eq!(console.screens().len(), 2);
    }

    #[test]
    fn what_the_kernel_cannot_serve_stops_the_process_with_a_report() {
        let mut console = Horizon::from_3dsx(&program(&[0xEF00_00FE], &[])).unwrap();
        console.run_frame();
        let why = console.fatal.clone().unwrap();
        assert!(why.contains("supervisor call 0xfe at 0x00100000"), "{why}");

        // A store to nowhere.
        let code = [0xE3A0_0000, 0xE580_0000]; // mov r0, #0 ; str r0, [r0]
        let mut console = Horizon::from_3dsx(&program(&code, &[])).unwrap();
        console.run_frame();
        let why = console.fatal.clone().unwrap();
        assert!(why.contains("DataAbort at 0x00100004"), "{why}");
        assert!(!console.running());
    }

    #[test]
    fn buttons_reach_the_pad() {
        let mut console = Horizon::from_3dsx(&hello()).unwrap();
        console.press(Button::A);
        console.press(Button::Y);
        assert_eq!(console.pad_held(), 1 | 1 << 11);
        console.release(Button::A);
        assert_eq!(console.pad_held(), 1 << 11);
    }
}
