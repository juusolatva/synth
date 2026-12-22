# synth

A small music-making app written in Rust:

- **Synthesizer**: sine, square, saw, triangle and noise oscillators, a state-variable filter, envelopes and an LFO, used to build instrument patches (bass, lead, pad, drums).
- **Sequencer**: a horizontal arrangement timeline of clips on tracks, with a piano-roll / step pattern editor, looping, undo and WAV export.
- **Mixer**: one channel strip per track (gain, pan, mute/solo, insert effects, sends), return buses, and a master chain ending in a limiter, with metering.

The first frontend is a terminal UI (ratatui + crossterm). The audio engine is a UI-agnostic library, so an egui GUI can be added later without changing it.

## Status

M3 is done: a 16-voice synth (sine, triangle, PolyBLEP saw and pulse, white noise, ADSR, voice stealing, mono/legato with glide, a resonant multimode filter with its own envelope, keytrack and velocity, and an LFO on pitch, cutoff, level and pulse width) plays through PipeWire (or ALSA). The master chain has a click-free fader and a brickwall limiter at -1 dBFS, and output is bit-identical whatever buffer size the device uses (for the same sequence of commands; commands take effect at the next 64-frame block). M4 adds patches as data: a serde patch model and RON preset files in `project`, three factory presets (Sub Pluck Bass, Saw Lead, Warm Pad), `engine::synth::compile_patch`, and live patch swaps (`Command::SetPatch`) that never allocate or free on the audio thread; replaced patches go back to the UI thread through a garbage queue. M5 adds the song model in `project`, still with no audio: tracks, clips, patterns and notes, the mixer data, a tempo map with exact tick-to-frame conversion, `*.song.ron` save and load (header probe, validation, atomic write), a compiler from the song to a per-track `Score`, and `Edit` plus `History` for undo and redo (checked by property tests). M6 adds the sequencer to the engine: a sample-accurate transport (play, pause, stop, seek, loop) that plays a compiled `Score` with the same events at any buffer size, live score swaps (`Command::SetScore`) with no stuck notes, and an offline renderer that writes WAV files (32-bit float, or 16/24-bit with seeded dither) that are bit-identical from run to run, plus an embedded demo song. M7 is the first thin slice of the terminal app: a transport bar (position, tempo, loop, patch, CPU, xruns, master meter), a one-pattern step grid you toggle with the keyboard, a patch picker with the factory presets, play/stop/loop, undo and redo, a `:` command line and a help overlay generated from the keymap, so you can build a loop and hear it. M8 adds the mixer core to the engine: every track has its own strip and instrument (trim, fader, pan law, mute, solo and solo-safe, sends and inserts), return buses, a master chain (inserts, fader, limiter) and meters, so all tracks sound live and in exports, and every mixer edit, with undo and redo, reaches the engine as commands (checked by an engine-mirror property test). The Mixer screen (M12) is built; its manual listening checklist is still open. See [PLAN.md](PLAN.md) for the architecture, design decisions and milestones (M0 to M19).

## Mixer

The engine has a strip per track (trim, fader, pan with four pan laws, mute, solo, solo-safe, up to 8 inserts, up to 8 sends), up to 8 return buses, and a master chain: inserts, fader, then a brickwall limiter. The built-in insert effects are an EQ (high-pass, four bands, low-pass), a multimode filter, a compressor (with a sidechain key from another track), a delay, a reverb and a drive. A track can be key-only (heard nowhere, feeding sidechains) and routing is rejected when it would form a cycle. Every strip and the master have peak, RMS and clip meters that a UI reads without missing a peak. The mixer is edited with `Edit`s (so it is undoable) and has a TUI screen (`4`): strips with eighth-block meters, a fader and gain-reduction column, insert and send rows, return buses, the pinned master and an insert editor panel. Keys are listed below.

## Layout

`gui/` does not exist yet. `presets/` holds the factory presets and `songs/` the demo song (RON, both embedded into the build).

```
crates/
  dsp/       pure DSP building blocks
  project/   song model, undo, timing, compile to Score
  engine/    synth, sequencer, mixer (strips, returns, routing, meters), effects (EQ, Filter, Compressor, Delay, Reverb, Drive), offline render
  audio-io/  cpal device I/O (the only crate that touches cpal)
  app-core/  frontend-independent application logic
  tui/       terminal frontend (binary)
  gui/       egui frontend (binary, later)
presets/     factory patches (*.ron)
songs/       the demo song (*.song.ron)
```

## Building and running

Linux only. You need a stable Rust toolchain (edition 2024, so Rust 1.95 or newer); `rust-toolchain.toml` selects stable with rustfmt and clippy. cpal needs the ALSA headers, and its native PipeWire backend needs the PipeWire headers and libclang:

```sh
sudo dnf install alsa-lib-devel pipewire-devel clang-libs                 # Fedora
sudo apt install libasound2-dev libpipewire-0.3-dev libclang-dev          # Debian/Ubuntu
```

```sh
cargo run --release -p tui                    # the `synth` binary
cargo run --release -p tui -- --list-devices  # hosts and output devices
cargo run --release -p tui -- --host alsa --device alsa:pipewire --buffer 512
cargo run --release -p tui -- --no-audio      # UI only
cargo run --release -p tui -- --no-mouse      # do not capture the mouse (see Mouse below)
cargo run --release -p tui -- songs/demo.song.ron   # open a song (default: a new empty song)
```

The TUI opens on the Pattern screen (a step grid of 1/16 steps, one row per semitone; a new song has a 4-bar pattern, 64 steps, and `:bars N` changes the length). It needs a terminal of at least 100x30. Keys (`?` shows the full list, generated from the keymap in `crates/app-core/src/default_keymap.toml`):

| Keys | Action |
|---|---|
| `h j k l` or arrows | move the cursor (step, pitch); `H` `L` one bar; `K` `J` one octave |
| `Enter` | toggle the step at the cursor (it sounds when stopped); `x` deletes it; `[` `]` velocity |
| `Space` | play / stop (stop returns to the play start); `P` plays from the cursor; `Home` to the start (bar 1) |
| `Ctrl-l` | loop on / off |
| `p` | patch picker (Init and the factory presets); `{` `}` switch pattern |
| `u` / `Ctrl-r` | undo / redo |
| `1`-`4`, `Tab` | switch screen (Arrangement, Pattern, Instrument and Mixer) |
| `Ctrl-s` | save (like `:w`; needs a file name) |
| `F` | follow the playhead on / off |
| Mixer | `h l` strip; `J` `K` area (Level, Inserts, Sends); on Level `j k` the fader (1 dB, `Shift` 0.1), `H L` pan, `p` centre the pan, `0` 0 dB, `-` `=` trim, `Enter` type a value, `m` `s` mute and solo, `o` output to Master or key-only, `c` `C` clear the clip latch of the strip / of all; in Inserts `j k` pick, `a` add, `x` remove, `b` bypass, `<` `>` move, `e` or `Enter` edit, `S` sidechain key (compressor); in Sends `j k` pick, `a` add, `H L` level, `p` pre/post, `x` remove; `R` new return. The master fader is edited on the master strip (`j k`). In the insert editor `j k` row, `h l` coarse, `H L` fine, `0` default, `Enter` type a value, `b` `S`, `e` or `Esc` close |
| Arrangement | `h l` `H L` move the cursor by the snap / a bar, `j k` between tracks, `,` `.` snap, `z` `Z` zoom; `n` new clip, `N` new pattern and clip, `Enter`/`i` open, `x` delete, `d` duplicate, `c` set pattern, `S` split, `<` `>` move, `J` `K` to another track, `+` `-` resize, `m` mute the clip, `M` mute the track, `s` solo the track, `T` new track, `[` `]` loop start / end, `g` seek, `P` play from the cursor |
| `:` | command line: `:w [PATH]` save (`:w PATH` refuses to overwrite another existing file; `:w! PATH` does), `:wq`, `:e [PATH]` / `:new` load a song or start a new one (refuse with unsaved changes; `:e!` and `:new!` discard), `:bpm N`, `:bars N` (pattern length, with its clip and loop), `:track` new track, `:deltrack` delete a track (the highlighted one on the Arrangement), `:trackname TEXT`, `:return [NAME]` new return, `:delreturn`, `:returnname TEXT`, `:panlaw 0|-3|-4.5|-6`, `:newpat [BARS]` new pattern and clip, `:clone` copy the pattern, `:name TEXT` rename the pattern, `:mouse [on\|off]` capture the mouse or give text selection back, `:q` (refuses with unsaved changes), `:q!` |
| `?` | help |
| `q` | quit, like `:q`: with unsaved changes it refuses and says so (`:w` to save, `:q!` to quit without saving) |
| `Ctrl-c` | quit at once, losing unsaved changes (like `:q!`) |

**Mouse.** The TUI captures the mouse by default (a hint at startup says so), which is why the terminal's own text selection does not work. `:mouse off` (or starting with `--no-mouse`) gives it back, `:mouse on` captures again, and `:mouse` alone shows the state. With capture off, some terminals (GNOME Terminal, kitty) turn the wheel on the alternate screen into Up and Down arrow keys, which then move the cursor or, on the Mixer, a fader. That is the terminal's doing, not the app's. Under tmux, `set -g mouse on` is needed for the mouse to reach the app. If a crash leaves capture on in your terminal, `reset` fixes it.

Every mouse action has a keyboard equivalent and the same undo step: a drag is one undo step (`u` returns it whole), a drag that ends where it began leaves no step, and `Esc` during a drag cancels it. Drags snap to the grid. The wheel and Ctrl-wheel do not move the cursor; the next key shows the cursor again. The mouse is ignored below 100x30, in the command line, in text entry and while a picker or the help is open.

| Screen | Mouse |
|---|---|
| Pattern | click: cursor (and leaves Visual); double click on an empty cell: add a note (like `Enter`); click on a note: cursor on it; right click on a note: delete (like `x`); drag a note: move it in time and pitch (the whole selection in Visual); drag from its last cell: resize (like `<` `>`); drag from an empty cell: rectangle select (Visual); wheel: scroll pitch, Alt-wheel: scroll time, Ctrl-wheel: zoom at the pointer |
| Arrangement | click a lane: cursor and track; click a track header: select it; click the ruler: seek (like `g`); drag a clip: move it (also to another track); drag a clip's last cell: resize; drag a loop marker: set the loop edge (like `[` `]`); wheel: scroll tracks, Alt-wheel: scroll time, Ctrl-wheel: zoom |
| Instrument | click a row: select it; press or drag on a value bar: set the value (the bar is 8 cells, so use `h l` or `Enter` for exact values); wheel: scroll the list |
| Mixer | click a strip name: select it; drag a fader or the pan slider: set it (pressing the current position changes nothing); wheel: scroll the strips |

The wheel's scrolling also has keys: `Ctrl-y` and `Ctrl-e` scroll up and down, `Alt-h` and `Alt-l` left and right, none of them moving the cursor. Not built: clicks on the transport bar and the screen tabs.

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
# Coverage, as the CI SonarQube job runs it: the tests plus both smoke scripts against instrumented
# binaries (needs cargo-llvm-cov and `rustup component add llvm-tools-preview`). The parentheses keep
# the instrumented environment out of your shell.
(eval "$(cargo llvm-cov show-env --sh)" && cargo llvm-cov clean --workspace \
  && cargo test --workspace && cargo build -p tui && cargo build -p audio-io --example keyboard \
  && scripts/smoke-tui.py "$CARGO_LLVM_COV_TARGET_DIR/debug/synth" \
  && scripts/smoke-keyboard.py "$CARGO_LLVM_COV_TARGET_DIR/debug/examples/keyboard" \
  && cargo llvm-cov report --lcov --output-path lcov.info)
```
