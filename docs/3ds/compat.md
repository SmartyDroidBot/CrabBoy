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

Next: find what the wait loop at 0x0027a210 is waiting for (which service or
object should signal event 0x1b / set the flag at `[r4+0x77]`), then continue
F1 (boot to first frame) and F2 (fragment lighting, GPU output).
