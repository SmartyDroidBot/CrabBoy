//! DSP backend that runs the game's own firmware on the Teakra port
//! (`teak-dsp`). The firmware is copied into DSP RAM by `LoadComponent` and
//! stepped once per audio frame; the samples its audio port produces are
//! appended to the console's audio buffer. Mailbox registers and the
//! semaphore are the Teak APBP ones; pipes are kept as plain queues until the
//! firmware side of the pipe protocol is modelled.

use super::{DspBackend, FRAME_CYCLES};
use crate::horizon::Horizon;
use ctr_core::bus::{PhysMem, Region};
use std::collections::{BTreeMap, VecDeque};
use teak_dsp::{ArmEvent, Bus, Teak};

/// DSP cycles in one ARM11 audio frame: the DSP clock is half the ARM11
/// clock (134,055,928 Hz against 268,111,856 Hz).
pub const DSP_FRAME_CYCLES: u64 = FRAME_CYCLES / 2;

/// The top of the audio backlog kept for a frontend that never drains.
const MAX_AUDIO_SAMPLES: usize = 65_536;

/// The DSP's view of memory: its own RAM, and the ARM's physical memory for
/// AHBM transfers.
struct HorizonBus<'a> {
    mem: &'a mut PhysMem,
}

impl Bus for HorizonBus<'_> {
    fn ram(&mut self) -> &mut [u8] {
        self.mem.region_mut(Region::DspRam)
    }

    fn ahb_read8(&mut self, addr: u32) -> u8 {
        self.mem.slice(addr, 1).map_or(0, |s| s[0])
    }

    fn ahb_write8(&mut self, addr: u32, value: u8) {
        if let Some(s) = self.mem.slice_mut(addr, 1) {
            s[0] = value;
        }
    }
}

/// The firmware-running DSP backend.
#[derive(Default)]
pub struct TeakDsp {
    teak: Teak,
    loaded: bool,
    running: bool,
    pipes: BTreeMap<u32, VecDeque<u8>>,
    interrupts: Vec<(u32, u32)>,
}

impl TeakDsp {
    pub fn new() -> Self {
        TeakDsp::default()
    }

    /// Whether the firmware is loaded and being stepped.
    pub fn is_running(&self) -> bool {
        self.running
    }

    /// Step the firmware for one audio frame and collect its output.
    fn run_frame(&mut self, h: &mut Horizon) {
        {
            let mut bus = HorizonBus { mem: &mut h.mem };
            self.teak.run(&mut bus, DSP_FRAME_CYCLES);
        }
        for [left, right] in self.teak.take_samples() {
            h.audio.push(left as f32 / 32768.0, right as f32 / 32768.0);
        }
        for event in self.teak.take_events() {
            match event {
                ArmEvent::Data(register) => self.interrupts.push((1, register as u32)),
                ArmEvent::Semaphore => self.interrupts.push((0, 0)),
            }
        }
        h.audio.keep_newest(MAX_AUDIO_SAMPLES);
    }
}

impl DspBackend for TeakDsp {
    fn load(&mut self, h: &mut Horizon, component: &[u8]) -> bool {
        self.teak.reset(h.mem.region_mut(Region::DspRam));
        let ram = h.mem.region_mut(Region::DspRam);
        let len = component.len().min(ram.len());
        ram[..len].copy_from_slice(&component[..len]);
        self.loaded = true;
        self.running = true;
        h.schedule_service("dsp::DSP", FRAME_CYCLES, 0);
        true
    }

    fn unload(&mut self, h: &mut Horizon) {
        self.loaded = false;
        self.running = false;
        self.teak.reset(h.mem.region_mut(Region::DspRam));
    }

    fn recv_data(&mut self, _h: &mut Horizon, register: u32) -> u16 {
        if !self.loaded {
            return 0;
        }
        self.teak.recv_data((register & 0xF) as usize)
    }

    fn recv_data_is_ready(&mut self, _h: &mut Horizon, register: u32) -> bool {
        if !self.loaded {
            return false;
        }
        self.teak.recv_data_is_ready((register & 0xF) as usize)
    }

    fn send_data(&mut self, _h: &mut Horizon, register: u32, value: u16) {
        self.teak.send_data((register & 0xF) as usize, value);
    }

    fn send_data_is_empty(&mut self, _h: &mut Horizon, register: u32) -> bool {
        self.teak.send_data_is_empty((register & 0xF) as usize)
    }

    fn set_semaphore(&mut self, _h: &mut Horizon, bits: u16) {
        self.teak.set_semaphore(bits);
    }

    fn semaphore(&mut self, _h: &mut Horizon) -> u16 {
        self.teak.semaphore()
    }

    fn clear_semaphore(&mut self, _h: &mut Horizon, bits: u16) {
        self.teak.clear_semaphore(bits);
    }

    fn mask_semaphore(&mut self, _h: &mut Horizon, bits: u16) {
        self.teak.mask_semaphore(bits);
    }

    fn write_pipe(&mut self, _h: &mut Horizon, channel: u32, data: &[u8]) {
        self.pipes.entry(channel).or_default().extend(data);
    }

    fn read_pipe(&mut self, _h: &mut Horizon, channel: u32, len: usize) -> Vec<u8> {
        let queue = self.pipes.entry(channel).or_default();
        let len = len.min(queue.len());
        queue.drain(..len).collect()
    }

    fn pipe_readable(&mut self, _h: &mut Horizon, channel: u32) -> u16 {
        self.pipes.get(&channel).map_or(0, VecDeque::len) as u16
    }

    fn event(&mut self, h: &mut Horizon, _tag: u32) {
        if !self.loaded || !self.running {
            return;
        }
        self.run_frame(h);
        h.schedule_service("dsp::DSP", FRAME_CYCLES, 0);
    }

    fn take_interrupts(&mut self) -> Vec<(u32, u32)> {
        std::mem::take(&mut self.interrupts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ipc::Request;
    use crate::service::dsp::Dsp;
    use crate::service::testing::{self, run_for};
    use crate::service::Service;
    use emu_core::System;

    /// Firmware that writes two sample words into audio port 0 and transmits
    /// for ever (the same program `teak-dsp` tests with).
    fn sample_firmware() -> Vec<u8> {
        let mov_imm = |reg: u16| 0x5E00 | reg;
        let program: [u16; 14] = [
            mov_imm(24),
            0x1111,
            0xD4BC,
            0x82C6,
            mov_imm(24),
            0x2222,
            0xD4BC,
            0x82C6,
            mov_imm(24),
            1,
            0xD4BC,
            0x82BE,
            0x57F0,
            0x0000,
        ];
        program.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    #[test]
    fn loaded_firmware_produces_samples_on_the_audio_buffer() {
        let mut h = testing::console();
        h.install_service("dsp::DSP", Box::new(Dsp::with(Box::new(TeakDsp::new()))));
        let firmware = sample_firmware();
        let tls = h.kernel.threads[h.kernel.current.unwrap()].tls;
        // LoadComponent(size, program mask, data mask, data mask, firmware).
        let session = testing::connect(&mut h, "dsp::DSP");
        testing::write_bytes(&mut h, tls + 0x300, &firmware);
        let reply = testing::send(
            &mut h,
            session,
            &[
                0x0011_00C2,
                firmware.len() as u32,
                0xFF,
                0xFF,
                0x3000A,
                tls + 0x300,
            ],
        );
        assert_eq!(reply[1], 0, "LoadComponent succeeds");
        assert_eq!(reply[2], 1, "firmware reported loaded");

        // Two audio frames: the port emits its first sample pair after a
        // period, then one pair per period.
        run_for(&mut h, FRAME_CYCLES * 2);
        let audio = h.take_audio();
        assert!(
            audio.samples.len() >= 6,
            "expected samples, got {}",
            audio.samples.len()
        );
        let first = (audio.samples[0] * 32768.0).round() as i32;
        let second = (audio.samples[1] * 32768.0).round() as i32;
        assert_eq!((first, second), (0x1111, 0x2222));
    }

    #[test]
    fn unloading_stops_the_firmware() {
        let mut h = testing::console();
        let mut dsp = TeakDsp::new();
        let firmware = sample_firmware();
        assert!(dsp.load(&mut h, &firmware));
        dsp.unload(&mut h);
        assert!(!dsp.is_running());
        dsp.event(&mut h, 0);
        assert!(h.take_audio().samples.is_empty());
    }

    #[test]
    fn the_service_with_the_teak_backend_answers_the_mailbox() {
        let mut h = testing::console();
        let mut dsp = Dsp::with(Box::new(TeakDsp::new()));
        let request = |words: &[u32]| Request {
            words: words.to_vec(),
        };
        // Not loaded: send_data_is_empty is true and recv_data reads zero.
        let reply = dsp.call(&mut h, 0, &request(&[0x0001_0040, 0]));
        assert_eq!(reply.encode()[2], 0);
        let reply = dsp.call(&mut h, 0, &request(&[0x0002_0040, 0]));
        assert_eq!(reply.encode()[2], 0);
    }
}
