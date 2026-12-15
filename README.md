# synth

A small music-making app written in Rust:

- **Synthesizer**: sine, square, saw, triangle and noise oscillators, a state-variable filter, envelopes and an LFO, used to build instrument patches (bass, lead, pad, drums).
- **Sequencer**: a horizontal arrangement timeline of clips on tracks, with a piano-roll / step pattern editor, looping, undo and WAV export.
- **Mixer**: one channel strip per track (gain, pan, mute/solo, insert effects, sends), return buses, and a master chain ending in a limiter, with metering.

The first frontend is a terminal UI (ratatui + crossterm). The audio engine is a UI-agnostic library, so an egui GUI can be added later without changing it.

## Status

Planning. Nothing is implemented yet. See [PLAN.md](PLAN.md) for the architecture, design decisions and milestones (M0 to M19).

## Planned layout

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

## Building (once M0 lands)

```sh
cargo build --release
cargo run --release -p tui
cargo test
```

On Linux you need the ALSA development headers (`alsa-lib-devel` on Fedora, `libasound2-dev` on Debian/Ubuntu) for `cpal`.
