# synth

A small music-making app written in Rust:

- **Synthesizer**: sine, square, saw, triangle and noise oscillators, a state-variable filter, envelopes and an LFO, used to build instrument patches (bass, lead, pad, drums).
- **Sequencer**: a horizontal arrangement timeline of clips on tracks, with a piano-roll / step pattern editor, looping, undo and WAV export.
- **Mixer**: one channel strip per track (gain, pan, mute/solo, insert effects, sends), return buses, and a master chain ending in a limiter, with metering.

The first frontend is a terminal UI (ratatui + crossterm). The audio engine is a UI-agnostic library, so an egui GUI can be added later without changing it.

## Status

M0 (workspace skeleton) is done: the crates exist, CI is set up, and `synth` opens an empty terminal UI that you can quit. There's no sound yet; that comes in M1. See [PLAN.md](PLAN.md) for the architecture, design decisions and milestones (M0 to M19).

## Layout

`gui/` does not exist yet, and `presets/` is still empty.

```
crates/
  dsp/       pure DSP building blocks
  project/   song model, undo, timing, compile to Score
  engine/    synth, sequencer, mixer, effects, offline render
  audio-io/  cpal device I/O (the only crate that touches cpal)
  app-core/  frontend-independent application logic
  tui/       terminal frontend (binary)
  gui/       egui frontend (binary, later)
presets/     factory patches (*.ron)
```

## Building and running

Linux only. You need a stable Rust toolchain (edition 2024, so Rust 1.85 or newer); `rust-toolchain.toml` selects stable with rustfmt and clippy. From M1 you also need the ALSA development headers for `cpal`, plus PipeWire headers if the native PipeWire backend is used:

```sh
sudo dnf install alsa-lib-devel pipewire-devel     # Fedora
sudo apt install libasound2-dev libpipewire-0.3-dev # Debian/Ubuntu
```

```sh
cargo run -p tui                  # starts the `synth` binary; q or Ctrl-C quits, 1-4 / Tab switch screens
cargo run --release -p tui
```

## Checks (same as CI)

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
scripts/check-deps.sh             # enforces the crate boundaries from PLAN.md 2.1
cargo build -p tui && scripts/smoke-tui.py   # starts the TUI in a pseudo-terminal, quits, checks the terminal is restored
```
