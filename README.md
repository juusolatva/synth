# synth

A small music-making app written in Rust:

- **Synthesizer**: sine, square, saw, triangle and noise oscillators, a state-variable filter, envelopes and an LFO, used to build instrument patches (bass, lead, pad, drums).
- **Sequencer**: a horizontal arrangement timeline of clips on tracks, with a piano-roll / step pattern editor, looping, undo and WAV export.
- **Mixer**: one channel strip per track (gain, pan, mute/solo, insert effects, sends), return buses, and a master chain ending in a limiter, with metering.

The first frontend is a terminal UI (ratatui + crossterm). The audio engine is a UI-agnostic library, so an egui GUI can be added later without changing it.

## Status

M3 is done: a 16-voice synth (sine, triangle, PolyBLEP saw and pulse, white noise, ADSR, voice stealing, mono/legato with glide, a resonant multimode filter with its own envelope, keytrack and velocity, and an LFO on pitch, cutoff, level and pulse width) plays through PipeWire (or ALSA). The master chain has a click-free fader and a brickwall limiter at -1 dBFS, and output is bit-identical whatever buffer size the device uses (for the same sequence of commands; commands take effect at the next 64-frame block). M4 adds patches as data: a serde patch model and RON preset files in `project`, three factory presets (Sub Pluck Bass, Saw Lead, Warm Pad), `engine::synth::compile_patch`, and live patch swaps (`Command::SetPatch`) that never allocate or free on the audio thread; replaced patches go back to the UI thread through a garbage queue. M5 adds the song model in `project`, still with no audio: tracks, clips, patterns and notes, the mixer data, a tempo map with exact tick-to-frame conversion, `*.song.ron` save and load (header probe, validation, atomic write), a compiler from the song to a per-track `Score`, and `Edit` plus `History` for undo and redo (checked by property tests). M6 adds the sequencer to the engine: a sample-accurate transport (play, pause, stop, seek, loop) that plays a compiled `Score` with the same events at any buffer size, live score swaps (`Command::SetScore`) with no stuck notes, and an offline renderer that writes WAV files (32-bit float, or 16/24-bit with seeded dither) that are bit-identical from run to run, plus an embedded demo song. Until the mixer arrives in M8, only the track in slot 0 sounds. See [PLAN.md](PLAN.md) for the architecture, design decisions and milestones (M0 to M19).

## Layout

`gui/` does not exist yet. `presets/` holds the factory presets and `songs/` the demo song (RON, both embedded into the build).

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
songs/       the demo song (*.song.ron)
```

## Building and running

Linux only. You need a stable Rust toolchain (edition 2024, so Rust 1.85 or newer); `rust-toolchain.toml` selects stable with rustfmt and clippy. cpal needs the ALSA headers, and its native PipeWire backend needs the PipeWire headers and libclang:

```sh
sudo dnf install alsa-lib-devel pipewire-devel clang-libs                 # Fedora
sudo apt install libasound2-dev libpipewire-0.3-dev libclang-dev          # Debian/Ubuntu
```

```sh
cargo run --release -p tui                    # the `synth` binary
cargo run --release -p tui -- --list-devices  # hosts and output devices
cargo run --release -p tui -- --host alsa --device alsa:pipewire --buffer 512
cargo run --release -p tui -- --no-audio      # UI only
```

Keys (temporary until the M7 keymap): Space starts and stops a test note on the default synth patch, `[` `]` move it a semitone, `{` `}` an octave, `-` `+` move the master fader, `1`-`4` or Tab switch screens, `q` or Ctrl-C quits.

Without the TUI, `cargo run -p audio-io --example beep -- --gain-db -12 --seconds 2` plays a short arpeggio and prints stream statistics.

### Playing the synth from the keyboard

```sh
cargo run --release -p audio-io --example keyboard
```

`a w s e d f t g y h u j k o l p ; '` are a piano (`a` is C, the upper row holds the black keys; on a Nordic layout `ö` `ä` work as `;` `'`), `z` `x` shift by an octave, `1`-`4` pick the waveform (sine, triangle, saw, square), `5` toggles mono, `6` legato, `7` cycles glide, `8` toggles noise, `[` `]` move the filter cutoff a quarter octave down and up, `,` `.` the resonance by 0.05, `9` cycles the filter mode (LP, HP, BP, notch), `0` cycles the LFO-to-cutoff depth (0, 1, 2, 4 octaves) and `c` the filter-envelope depth (0, 2, 4 octaves), `v` loads the next preset (Init, Sub Pluck Bass, Saw Lead, Warm Pad; the other keys then continue from the preset's values), `-` and `=` (or `+`) move the master fader down and up by 3 dB, Space is panic and Esc or Ctrl-C quits. In kitty (or another terminal with the kitty keyboard protocol) notes sustain while held and chords work. Elsewhere, and with `--no-kitty`, each press plays for a fixed gate (`--gate-ms`, default 300) that key repeat extends; tapping a key again within its gate only extends the note, so use a shorter gate for fast repeats. If the example is killed by a signal, run `reset` to restore the terminal. It takes the same `--host`, `--device` and `--buffer` options as the TUI.

### Rendering and playing a song

```sh
cargo run --release -p engine --example render -- [SONG.song.ron] [-o OUT.wav] [--rate N] [--depth f32|16|24] [--range song|loop] [--tail-s S]
cargo run --release -p audio-io --example play -- [SONG.song.ron] [--loop] [--host NAME] [--device ID] [--buffer FRAMES]
```

`render` writes a WAV file (default `demo.wav` for the embedded demo song, 48 kHz, 32-bit float) and prints the duration, peak, render speed and counters. `--range loop` renders the loop region once, and the tail continues until the output stays below -80 dBFS for half a second (at most `--tail-s`, default 10). Repeated renders on one machine are byte-identical. `play` plays the song through the audio device and shows the position, CPU load and xruns; it stops 2 s after the song end, or with `--loop` repeats the loop region until Ctrl-C.

## Checks (same as CI)

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
scripts/check-deps.sh             # enforces the crate boundaries from PLAN.md 2.1
cargo build -p tui && scripts/smoke-tui.py   # starts the TUI in a pseudo-terminal, quits, checks the terminal is restored
scripts/smoke-tui.py --with-audio            # same, but opening the real audio device (not in CI)
cargo build -p audio-io --example keyboard && scripts/smoke-keyboard.py   # keyboard example: kitty and fallback modes, terminal restored
osv-scanner scan --no-resolve -r ./   # known vulnerabilities in Cargo.lock (separate workflow; ignores with reasons in osv-scanner.toml)
cargo llvm-cov --workspace --lcov --output-path lcov.info   # coverage, as the CI SonarQube job runs it (needs cargo-llvm-cov and `rustup component add llvm-tools-preview`)
```
