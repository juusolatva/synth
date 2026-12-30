# AGENTS.md

Guidance for coding agents working in this repository.

## Source of truth

- [PLAN.md](PLAN.md) holds the architecture, unified decisions (section 2.2) and milestones (section 9). Follow it. If a change needs to depart from it, update PLAN.md in the same commit and say why.
- Work milestone by milestone. A milestone is done only when its "Done when" checks pass.

## Crate boundaries (check with `cargo tree`)

- `dsp`: no dependencies (optional `libm`).
- `project`: serde model, undo, timing, `compile`. No audio, no threads.
- `engine`: depends on `dsp` and `project`. Never on `cpal` or any UI crate.
- `audio-io`: the only crate that uses `cpal` and `midir`.
- `app-core`: never imports `ratatui`, `crossterm` or `egui`.
- `frontend`: what the TUI and the GUI share outside `app-core` (arguments, devices, folders, signals, start and end of a session). It may use `audio-io`, never a UI crate.
- `tui` / `gui`: rendering and native-input translation only. Application logic belongs in `app-core`.
- Mouse (PLAN.md 6.7): geometry (`geom*.rs`, `mixer_layout.rs`), hit-tests (`hit*.rs`) and gestures (`pointer*.rs`, `drag.rs`, `wheel.rs`) live in `app-core` on a crossterm-free `Pointer`; `tui` only maps `MouseEvent` to `Pointer`, owns capture and draws from the same geometry structs. `gui` also says where in the cell the pointer is (`Pointer.within`, `spot.rs`, PLAN.md 6.8); with `None` a gesture must stay as the terminal has it. A gesture makes no new `Edit` or `Command`: it calls what a key calls, inside a `History` gesture so a drag is one undo step, and gets a row in `tests/gestures.rs` and, if it edits by a drag, a case in `tests/fine_mouse.rs`.

## Real-time rules (audio thread: `Engine::process` and everything it calls)

- No allocation, deallocation, locks, blocking calls, I/O, logging or `println!`.
- Never drop a `Box`, `Arc` or `Vec` on the audio thread. Retire values through the garbage queue (PLAN.md section 2.5).
- No strings or hashing on the audio path. Parameters are addressed by `ParamId(u32)`.
- Commands are drained only at internal 64-frame block boundaries, so output is identical for any callback size.
- Time is an integer frame counter (`i64`) and ticks at PPQ 960 (`Tick = i64`). Never accumulate floating-point time.
- Keep `size_of::<Command>() <= 32`. Box larger payloads.
- Sample rate comes from the device. Never hardcode 44100 or 48000.
- Guard against NaN and denormals: clamp filter cutoff and Q, terminate envelopes, use `FtzGuard`.

## Testing

- Before committing, run the same checks as CI: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo test -p engine --test golden_render -- --include-ignored` (a local check that CI does not run: bit-exact render on the libm it was pinned on; see "Working on another machine"), `scripts/check-deps.sh` (crate boundaries), `python3 -m unittest discover -s scripts -p 'test_*.py'` (smoke helpers), `cargo build -p tui && scripts/smoke-tui.py` (TUI starts, quits and restores the terminal, including on panic; mouse capture, clicks, drags and wheel through `scripts/smoke_mouse.py`; the help opened, paged, scrolled to its end and closed; the kitty keyboard flags and held notes of piano mode through `scripts/smoke_piano.py`; MIDI from a named pipe through `scripts/smoke_midi.py`; a take recorded from that pipe and undone, and `:export` into a temporary directory, through `scripts/smoke_record.py`; a cutoff lane made from the Instrument screen, changed, undone and played, and a point added, dragged and undone by mouse, through `scripts/smoke_automation.py`; a mod slot set by keys and one by mouse on the Mod page, a drag undone and redone, the song saved and reopened, through `scripts/smoke_matrix.py`; a sound and an effect chain saved, loaded in a new song after a restart and deleted, the sound renamed, beside a broken file, through `scripts/smoke_presets.py`; recovery through `scripts/smoke_recover.py`: a killed saved and never saved song recovered and saved, SIGTERM keeping and `:q!` removing the recovery file, and the last write on the way out; every start gets a new temporary `XDG_STATE_HOME` and `XDG_CONFIG_HOME`), `scripts/smoke-tui.py --unplug` (debug null device is lost and rebuilt), `cargo test -p engine --release --test cpu_budget -- --ignored` (CPU budget gate; `SYNTH_CPU_BUDGET` overrides the 0.25 default; the effects gate measures the reference and the reference plus effects, requires the latter under 0.35 (`SYNTH_FX_CPU_BUDGET`) and the added load under 0.12; the drum kit gate requires the reference plus one kit track under the same 0.35 and the added load under 0.05; the ride gate requires the reference plus kit with the ride hit on every eighth under the same 0.35 and the added load over the reference plus kit without its ride under 0.02; the crash gate requires the reference plus kit with the crash hit on every eighth under the same 0.35 and the added load over the reference plus kit without its crash under 0.01; the channel gate requires the reference plus kit with a Compressor and an EQ on every pad and one shared reverb return under the same 0.35 and the added load over the reference plus kit under 0.06; the lanes gate requires the reference with four moving automation lanes on every track under the same 0.35 and the added load under 0.02; the matrix gate requires the reference with all eight mod slots in use on every track under the same 0.35 and the added load under 0.025; the unison gate requires the reference with both saws of every track seven high in stereo under the same 0.35 and the added load under 0.135; the amp gate requires the reference with a Distortion Drive and a Cabinet with the Modern amp on 4 tracks under the same 0.35 and the added load under 0.15; the pedalboard gate requires the reference with that pedal, amp and cabinet, a Chorus and a Phaser in the instrument channels of 4 tracks under the same 0.35 and the added load under 0.19; the string gate requires the reference with a string in all 64 voices, ringing and feeding back, under the same 0.35 and the added load under 0.14; see PLAN.md section 10), `cargo build -p gui && scripts/smoke-gui.py` (synth-gui in a window on an X server of its own: keys, a drag on the Arrangement, one on the Pattern, one on the Instrument screen and two on the Mixer (one of less than a row), the close button over unsaved changes, SIGTERM; needs `xvfb` and `libxtst6`), and `cargo build -p audio-io --example keyboard && scripts/smoke-keyboard.py` (the same for the keyboard example, in kitty and fallback modes).
- When adding a crate dependency that a boundary rule covers, keep `scripts/check-deps.sh` in sync with the rules above.
- Every DSP component gets unit tests (see PLAN.md section 10).
- `cargo test -p dsp ride -- --ignored` compares the ride cymbal bit for bit with the sound chosen by ear (a local check, as the golden render: the bits depend on the libm). Its hashes change only for an intended change of sound.
- `cargo test -p dsp crash -- --ignored` does the same for the crash cymbal's nine buffers.
- The allocation-guard test and the callback-size invariance test (sizes 1, 17, 64, 512, 1021) must stay green.
- Every new `Edit` needs a correct inverse and a row in the Edit-to-Command table (PLAN.md section 4.4), covered by the property tests.

## Dependencies

- Before adding or using a crate API, check its current docs (Context7 or docs.rs). PLAN.md section 8 marks which crates are still unverified.
- A dependency with a licence that `about.toml` does not list stops the release build: read the licence before adding it there.
- Avoid on the audio path: `tokio`, `rand`, `arc-swap`, `triple_buffer`, general audio-graph crates.

## Style

- `unsafe` is denied workspace-wide. Allowed only with a scoped `#[allow(unsafe_code)]` and a `// SAFETY:` comment, in `dsp::denormal` (FtzGuard) and the test allocation guard (`crates/engine/tests/common/alloc_guard.rs`). Keep `[lints] workspace = true` in every crate.

- Units go in field names (`attack_s`, `cutoff_hz`, `gain_db`).
- All serialized structs use `#[serde(default)]`, and never `deny_unknown_fields`.
- Release and dev profiles use `panic = "abort"`.

## Working on another machine

Development may move to Ubuntu under WSL2, reached over SSH. Keep the repository on the Linux file system (not under `/mnt/c`), where builds are much slower.

To build and run every check:

- System packages, as CI installs them: `sudo apt-get install libasound2-dev libpipewire-0.3-dev libclang-dev`. The CI runner image already has the rest; a fresh Ubuntu also needs `build-essential`, `pkg-config`, `git`, `curl` and `python3` (the smoke scripts use only its standard library).
- For `scripts/smoke-gui.py`: `sudo apt-get install xvfb libxtst6 libgl1-mesa-dri libxkbcommon-x11-0`.
- Current stable Rust through `rustup`, not the distribution's packages: CI uses the newest stable, so run `rustup update stable` before the checks. `rust-toolchain.toml` adds rustfmt and clippy.
- `gh`, signed in, and the CodeScene MCP server, signed in with its OAuth login (not a token). `tmux` to keep sessions alive across SSH drops.

WSL2 cannot verify everything. Listening and real audio devices need a real Linux machine, and a CPU gate that passes on a fast desktop does not show that a slow laptop copes.

## How work is done here

- A milestone starts from a written spec, is built in stages, and each stage gets an independent review.
- One branch and pull request per half milestone. Wait for CI and the review bots. Answer every Gemini and Greptile comment, and the Sourcery comments that are declined; CodeScene's need no replies. The maintainer merges.
- Batch fixes into few pushes.
- Sounds are judged by the maintainer's ear, from rendered WAV variants. Never call a sound good from measurements.
- The golden render (`cargo test -p engine --test golden_render -- --include-ignored`) pins older sounds. Its expected values change only for an intended change of sound (`SYNTH_BLESS_GOLDEN=1`, see the test's header). The bit hashes depend on the libm, so on another system they can differ with no change in the code: compare against an unchanged checkout first.

## Releasing

`.github/workflows/release.yml` drafts a release from a signed `vX.Y.Z` tag; nothing is public until the maintainer publishes the draft. Tagging and publishing are the maintainer's: do either only when asked. Nothing goes to crates.io.

1. In a pull request, set `version` under `[workspace.package]` in `Cargo.toml`, the only place that has it (every crate and `--version` take it from there), and run `cargo update --workspace` for `Cargo.lock`. The first release, v0.1.0, needs no change.
2. Tag the merge commit on main: `git tag -s vX.Y.Z -m "synth vX.Y.Z" origin/main && git push origin vX.Y.Z`.
3. The workflow builds, tests and checks the packages, then drafts the release with a `.sha256` file per package (never one `SHA256SUMS` for all) and generated notes. v0 versions are pre-releases. A failure drafts nothing: fix it, delete the tag (`git push --delete origin vX.Y.Z`, `git tag -d vX.Y.Z`) and tag again.
4. Look at the draft, try a package, and publish it.

Pull requests that touch the code build and check the packages too, and keep them as workflow artifacts for 14 days. `scripts/package.sh` makes one locally in `dist/` (it needs `cargo install --locked cargo-about --features cli`); on a system newer than the glibc it allows, set `GLIBC_BASELINE`.

## CodeScene

The CodeScene Code Health check gates every PR, so check before committing and before pushing:

- After changing code, run `code_health_review` (CodeScene MCP) on the changed files. If Code Health drops, fix it and review again; `code_health_score` confirms the result.
- Before committing, run `pre_commit_code_health_safeguard` and only stop when it passes.
- Before pushing a PR branch, run `analyze_change_set` with `base_ref` `main`. It must report `quality_gates: passed`, because that is what the PR check enforces.
- Typical findings and fixes: files over 1000 lines (split by topic, e.g. `tests/common/` helpers), functions over 70 lines, more than 4 arguments (bundle into a small struct), nested conditionals (early returns, helper fns), duplicated test bodies (shared helper), and Primitive Obsession (take existing newtypes such as `Slot` or `SampleRate`, or a small parameter struct). Keep refactors behaviour-preserving and audio output bit-identical.
