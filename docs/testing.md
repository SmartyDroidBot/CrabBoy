# Testing and phase gates

Testing is part of every change, not a step at the end of a phase. A phase is
finished only when its gate (`tests/gates/<ID>.toml`) passes locally and in
CI.

## Layers

| Layer | What it protects | Where it lives |
|---|---|---|
| Regression | Existing behaviour never drifts; GB/GBA/3DS results stay stable | `tests/accuracy/`, CI frame-hash jobs |
| Behaviour | New code is tested with the code | unit tests, `insta` snapshots, `proptest` properties |
| Differential / golden | A new implementation matches the old reference | interpreter vs JIT, software vs hardware GPU, save-state fixtures, `golden_*` tests |
| Phase gates | A phase is really done before the next starts | `tests/gates/*.toml`, `phase-gate` binary |

## Running the gate

The `phase-gate` binary lives in `platforms/cli`. It must be run from inside
the repository (it walks up to the `tests/gates` directory):

```sh
cargo run -p crab-cli --bin phase-gate -- list
cargo run -p crab-cli --bin phase-gate -- check --phase P0
cargo run -p crab-cli --bin phase-gate -- golden --verify
cargo run -p crab-cli --bin phase-gate -- fixtures --verify
```

`check --phase Pn` runs every `[[checks]]` entry of `tests/gates/Pn.toml`:
- `kind = "command"` runs a shell command; optional `skip_if_missing` skips it
  (with a note) when a directory such as `roms/test-suites` is absent.
- `kind = "golden"` verifies every golden manifest recorded so far.
- `kind = "fixtures"` verifies the checksum manifest of `tests/fixtures/`.
- `kind = "docs"` asserts that documentation files exist and mention the
  required markers.

A non-zero exit means the phase is not done.

## Goldens (frozen behaviour per phase)

At the end of a phase the files listed under `[golden] files` in its gate
manifest are hashed into `tests/golden/<ID>.sha256`:

```sh
cargo run -p crab-cli --bin phase-gate -- golden --record --phase P0
```

`golden --verify` reads every recorded manifest, keeps the newest entry per
file (later phases override older ones), and fails if a file changed. To
re-pin a file deliberately, record it in a **new** phase manifest; older
manifests stay as history. Never edit an old `.sha256` by hand.

In addition to the file hashes, crates carry `golden_*` regression tests with
embedded expected hashes:
- `arm-core`: `golden_interpreter_state_hashes` (ARMv6K ARM + Thumb programs)
- `softfloat`: `golden_softfloat_sweep_hash` (all rounding modes and controls)
- `pica`: `golden_shader_program_hash` (shader interpreter pipeline)
- `emu-core`: `golden_state_codec_bytes` (save-state wire format)
- `gb-core` / `gba-core`: `golden_*_frame_hash_from_boot` and the P0 state
  fixtures.

A change to one of these hashes is a behavioural change: it must be justified
in the commit message and recorded in the next phase's golden manifest.

## Fixtures and old-version compatibility

`tests/fixtures/state/` holds compressed save states recorded at the end of
P0 (`gb_golden.state.gz`, `gba_golden.state.gz`). The compatibility tests load
each fixture into the current build, run frames, and require the same final
state hash as a fresh boot. A save-state format change needs:
1. a migration path for the old fixture,
2. a new fixture recorded alongside it,
3. a fresh golden entry for the new phase.

Fixtures are checksummed in `tests/fixtures/checksums.sha256`; after adding
a fixture on purpose run:

```sh
cargo run -p crab-cli --bin phase-gate -- fixtures --record
```

The ignored recorder tests regenerate the fixtures for a reviewed change:

```sh
cargo test -p gb-core --test fixtures_record -- --ignored --nocapture
cargo test -p gba-core --test fixtures_record -- --ignored --nocapture
```

Never commit ROMs, BIOS dumps, keys or proprietary screenshots; only
synthetic or openly licensed data belongs in fixtures.

## Properties, snapshots and benchmarks

- `proptest` properties assert that malformed input (arbitrary bytes, truncated
  containers) never panics: see `emu-core` state codec, `crab-systems`
  detection/loading, `ctr-fs` container parsers.
- `insta` snapshots pin review-visible text: `crab-systems` console catalogue.
  Update with `INSTA_UPDATE=always cargo test -p crab-systems`.
- `criterion` benchmarks live under `crates/*/benches/` (`arm-core` interpreter
  throughput and `pica` shader/TEV throughput are the baselines for the JIT
  and hardware-renderer phases). Run them in test mode with
  `cargo bench -p arm-core -p pica -- --test`.
- A `kind = "bench"` gate check runs a fixed GBA workload through the
  interpreter and fails below a conservative frames-per-second floor; it
  prints the measured number so regressions show in the log.

## CI

CI runs the fast jobs on every push and pull request: fmt, clippy, workspace
tests (default and `crab-systems/ctr`), wasm clippy, the MSRV check, and the
`gate` job (`phase-gate check --phase <current>`). Accuracy suites and
cross-architecture frame hashes run in their existing jobs; they are skipped
in the gate only when the ROM directory is absent.
