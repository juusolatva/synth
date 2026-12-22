# AGENTS.md

Guidance for coding agents working in this repository.

## Source of truth

- [PLAN.md](PLAN.md) holds the architecture, unified decisions (section 2.2) and milestones (section 9). Follow it. If a change needs to depart from it, update PLAN.md in the same commit and say why.
- Work milestone by milestone. A milestone is done only when its "Done when" checks pass.

## Crate boundaries (check with `cargo tree`)

- `dsp`: no dependencies (optional `libm`).
- `project`: serde model, undo, timing, `compile`. No audio, no threads.
- `engine`: depends on `dsp` and `project`. Never on `cpal` or any UI crate.
- `audio-io`: the only crate that uses `cpal`.
- `app-core`: never imports `ratatui`, `crossterm` or `egui`.
- `tui` / `gui`: rendering and native-input translation only. Application logic belongs in `app-core`.
- Mouse (PLAN.md 6.7): geometry (`geom*.rs`, `mixer_layout.rs`), hit-tests (`hit*.rs`) and gestures (`pointer*.rs`, `drag.rs`, `wheel.rs`) live in `app-core` on a crossterm-free `Pointer`; `tui` only maps `MouseEvent` to `Pointer`, owns capture and draws from the same geometry structs. A gesture makes no new `Edit` or `Command`: it calls what a key calls, inside a `History` gesture so a drag is one undo step, and gets a row in `tests/gestures.rs`.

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

- Before committing, run the same checks as CI: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `scripts/check-deps.sh` (crate boundaries), `python3 -m unittest discover -s scripts -p 'test_*.py'` (smoke helpers), `cargo build -p tui && scripts/smoke-tui.py` (TUI starts, quits and restores the terminal, including on panic; mouse capture, clicks, drags and wheel through `scripts/smoke_mouse.py`), `scripts/smoke-tui.py --unplug` (debug null device is lost and rebuilt), `cargo test -p engine --release --test cpu_budget -- --ignored` (CPU budget gate; `SYNTH_CPU_BUDGET` overrides the 0.25 default; the effects gate measures the reference and the reference plus effects, requires the latter under 0.35 (`SYNTH_FX_CPU_BUDGET`) and the added load under 0.12, see PLAN.md section 10), and `cargo build -p audio-io --example keyboard && scripts/smoke-keyboard.py` (the same for the keyboard example, in kitty and fallback modes).
- When adding a crate dependency that a boundary rule covers, keep `scripts/check-deps.sh` in sync with the rules above.
- Every DSP component gets unit tests (see PLAN.md section 10).
- The allocation-guard test and the callback-size invariance test (sizes 1, 17, 64, 512, 1021) must stay green.
- Every new `Edit` needs a correct inverse and a row in the Edit-to-Command table (PLAN.md section 4.4), covered by the property tests.

## Dependencies

- Before adding or using a crate API, check its current docs (Context7 or docs.rs). PLAN.md section 8 marks which crates are still unverified.
- Avoid on the audio path: `tokio`, `rand`, `arc-swap`, `triple_buffer`, general audio-graph crates.

## Style

- `unsafe` is denied workspace-wide. Allowed only with a scoped `#[allow(unsafe_code)]` and a `// SAFETY:` comment, in `dsp::denormal` (FtzGuard) and the test allocation guard (`crates/engine/tests/common/alloc_guard.rs`). Keep `[lints] workspace = true` in every crate.

- Units go in field names (`attack_s`, `cutoff_hz`, `gain_db`).
- All serialized structs use `#[serde(default)]`, and never `deny_unknown_fields`.
- Release and dev profiles use `panic = "abort"`.

## CodeScene

The CodeScene Code Health check gates every PR, so check before committing and before pushing:

- After changing code, run `code_health_review` (CodeScene MCP) on the changed files. If Code Health drops, fix it and review again; `code_health_score` confirms the result.
- Before committing, run `pre_commit_code_health_safeguard` and only stop when it passes.
- Before pushing a PR branch, run `analyze_change_set` with `base_ref` `main`. It must report `quality_gates: passed`, because that is what the PR check enforces.
- Typical findings and fixes: files over 1000 lines (split by topic, e.g. `tests/common/` helpers), functions over 70 lines, more than 4 arguments (bundle into a small struct), nested conditionals (early returns, helper fns), duplicated test bodies (shared helper), and Primitive Obsession (take existing newtypes such as `Slot` or `SampleRate`, or a small parameter struct). Keep refactors behaviour-preserving and audio output bit-identical.
