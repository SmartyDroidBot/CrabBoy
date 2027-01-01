# 3DS compatibility runs

Local-only runs against decrypted dumps the user owns; no ROM, key or
proprietary screenshot is committed. The dump used to drive functional work
is `roms/test-suites/3ds/Pokemon Ultra Sun (USA) (En,Ja,Fr,De,Es,It,Zh,Ko).3ds`
(ignored by `roms/**` and `**/*.3ds`).

```sh
cargo build --release -p crab-cli --bin ctr-diag
target/release/ctr-diag "<dump>.3ds" 300 --every=100 --compat --dump=/tmp/us
```

`--compat` prints frames rendered, frames per second, whether the console is
still running, and every service command no implemented service answered
(once per service/command).

## Pokemon Ultra Sun (USA), decrypted card image

Run of phase F0 (300 frames, release):

- loads as `CTR-P-A2AA` (program 00040000001B5000) in the high-level mode;
- 9 threads created; services opened so far: `APT`, `boss:U`, `cfg`,
  `dsp::DSP`, `frd:u`, `fs:USER`, `gsp::Gpu`, `hid`, `ldr:ro`, `ndm:u`,
  `srv:` port, `ptm:u`;
- 0 unhandled service commands, no fatal stop;
- both screens black, frame hashes constant from frame 20;
- after early `gsp::Gpu` register writes (three GX commands) no further GPU
  work is submitted. Thread 8 keeps clearing event handle 0x1b in a
  frame-wait loop (PC 0x0027a210); the other eight threads wait on objects
  or arbiters. Throughput about 470 frames/s, i.e. the wait loop is cheap
  and the game is not making progress.

### Follow-up findings (F1)

- `ctr-diag --objects` (and `Kernel::handle_list`) shows handle `0x1b`
  (object 40) is the event registered with `gsp::Gpu` command `0x13`
  (`[130042, 1, 0, 1b]` → result `0x2a07`). GSP signals it on every relayed
  interrupt, so thread 8 is the GPU/event thread idling in its frame-wait
  loop, not stuck on a missing event.
- Handle `0x14` (object 33) is the DSP audio-pipe interrupt event registered
  with `dsp::DSP`; the null DSP backend does signal it: the audio frame
  counters at `0x1FF50000`/`0x1FF70000` read 0xD0/0xCF after 60 frames.
- The other threads wait on arbiters (spinlocks in the 0x33…/0x6B… heap and
  stack ranges) or on events (thread 2 waits on objects 11, 12 and 15; thread
  1 on object 6). Since the GPU thread and lower-priority threads are
  starved or parked behind those arbiters while no further GX commands are
  submitted, the working hypothesis is a lock/wake-up problem in the kernel's
  arbitration or wait handling (or a service event the waiting threads
  expect), not a missing GPU job.

### Arbitration trace

`--trace=svc` now includes `svc 0x22` (ArbitrateAddress). The decoded waiting
addresses are `0x330BEC4C` (thread 3), `0x330BEC88` (thread 4), `0x6BD8DC`
(thread 5) and `0x32FE5F08` (thread 7):

- Threads 3 and 4 are ping-ponging on stack locks: thread 3 waits on
  `0x330BEC4C` / `0x330BEC50` / `0x330BEAB0`, thread 0 signals them (847
  signals in 8 frames); they are running, not stuck.
- Thread 5 waits once, at frame 1, on `0x6BD8DC` with type 1
  (`WAIT_IF_LESS_THAN`) and value 1, and nothing ever signals that address.
  The word reads 0 and `--watch=6BD8DC` shows no write at all during the run
  (zero-initialised). So a lock/flag that another thread or service was
  expected to set to 1 never changes.
- Thread 7 waits on `0x32FE5F08`/`0x32FE5F0C`; thread 0 signals it at frames
  7 and 8, so it makes slow progress.

Next: find what should set `0x6BD8DC` (a lock/flag in the game's heap) —
likely a subsystem thread that never runs because the scheduler parks
everything behind thread 8's event loop or a missing service notification —
then continue F1 (boot to first frame) and F2 (fragment lighting, GPU output).
