# synth

[![CI](https://img.shields.io/github/actions/workflow/status/juusolatva/synth/ci.yml?branch=main&label=CI)](https://github.com/juusolatva/synth/actions/workflows/ci.yml?query=branch%3Amain)
[![Security](https://img.shields.io/github/actions/workflow/status/juusolatva/synth/osv-scanner.yml?branch=main&label=security)](https://github.com/juusolatva/synth/actions/workflows/osv-scanner.yml?query=branch%3Amain)
[![Quality gate](https://sonarcloud.io/api/project_badges/measure?project=juusolatva_synth&metric=alert_status)](https://sonarcloud.io/summary/new_code?id=juusolatva_synth)
[![CodeScene Average Code Health](https://codescene.io/projects/89200/status-badges/average-code-health)](https://codescene.io/projects/89200)
[![Coverage](https://sonarcloud.io/api/project_badges/measure?project=juusolatva_synth&metric=coverage)](https://sonarcloud.io/component_measures?id=juusolatva_synth&metric=coverage)
[![Rust version](https://img.shields.io/badge/dynamic/toml?url=https%3A%2F%2Fraw.githubusercontent.com%2Fjuusolatva%2Fsynth%2Fmain%2FCargo.toml&query=%24.workspace.package.rust-version&label=rust&suffix=%2B&color=blue)](Cargo.toml)

A self-contained music-making app written in Rust:

- **Synthesizer**: sine, square, saw and triangle oscillators with unison, white or pink noise, a state-variable filter, envelopes, two LFOs that can follow the tempo and 8 mod slots, used to build instrument patches (bass, lead, pad, drums).
- **Plucked string**: a calculated guitar string in place of the oscillators, with clean, crunch and lead presets. No samples.
- **Drum kits**: synthesized kick, snare, closed and open hi-hat, crash and ride cymbal (the hats choke each other), a step grid to program them, and every pad's sound editable like any patch.
- **Sequencer**: a horizontal arrangement timeline of clips on tracks, with a piano-roll / step pattern editor, looping, undo and WAV export.
- **Live playing and recording**: the computer keyboard as a piano, MIDI keyboards, step-by-step note entry, and recording into clips with a count-in and a metronome.
- **Automation**: lanes of points that move a sound parameter, the fader, pan, a send or an effect over the song, edited under the arrangement with keys or the mouse.
- **Instrument effects**: every drum pad and synth sound can have up to 4 effects of its own, and a pad also its own level, pan, mute, choke group and sends to the returns.
- **Distortion and cabinet**: overdrive, distortion, fuzz and octave fuzz modes on the Drive effect, and a guitar amp and speaker cabinet made of filters.
- **Mixer**: one channel strip per track (gain, pan, mute/solo, insert effects, sends), return buses, and a master chain ending in a limiter, with metering.

The main frontend is a terminal UI (ratatui + crossterm). `synth-gui` shows the Arrangement and the Mixer in a window (egui), on the same engine, songs and keys; its Pattern and Instrument screens are not drawn yet.

## Status

M0 to M13 and M15 (autosave and recovery, and the help pages) are done, and M13b (instrument effects) passes its automated proofs and its manual checklist, except for the mouse in a second terminal, still open. M12b (mouse support on every screen, `:mouse`, `--no-mouse`, and `Ctrl-y` `Ctrl-e` `Alt-h` `Alt-l` scrolling) passed its manual checklist. M14 (live playing, step entry, recording and WAV export from the app) is built and passes its automated proofs; its manual checklists are open. So is M16 (automation lanes). So is M17 (synth depth: unison, mod slots, a second LFO, a mod envelope, tempo sync, pink noise and a ride cymbal). So is M17b (pedals and amp: distortion modes, amps and a cabinet, chorus, phaser and tremolo, and four guitar presets that carry their effects). So is M17d (your own sounds and effect chains, saved outside the song). So is M17c (a plucked string, with three presets). So is M17e (a calculated crash cymbal and a new snare in the kit). So is M18 (a first GUI). [TESTING.md](TESTING.md) has the open manual checks step by step. By milestone:

- M0: the workspace, CI, the `panic = "abort"` profile and the panic hook and terminal guard skeleton.
- M1: the safe sine beep: `audio-io` opens the default device, a `Command` queue over `rtrb` changes note and gain, 64-frame carry, `FtzGuard`, a master limiter with a NaN guard, and the allocation guard.
- M2: the synth voice (oscillators, ADSR, poly with voice stealing, mono/legato/glide) and the keyboard example.
- M3: a 16-voice synth with a resonant multimode filter, an LFO, a click-free master fader and a brickwall limiter. Output is bit-identical whatever buffer size the device uses.
- M4: patches as data (a serde patch model, RON presets, three factory presets) and live patch swaps that never allocate on the audio thread.
- M5: the song model (tracks, clips, patterns, notes, mixer data, tempo map), `*.song.ron` save and load, a compiler to a per-track `Score`, and `Edit` plus `History` for undo and redo.
- M6: the sequencer (sample-accurate transport, live score swaps) and an offline WAV renderer with a demo song.
- M7: the first terminal app: transport bar, patch picker, `:` command line and help overlay generated from the keymap.
- M8: the mixer core in the engine: a strip and instrument per track, sends and inserts, return buses, a master chain and meters.
- M9: the audio supervisor, with `--host` and `--device` selection and recovery when a device is lost.
- M10: the Instrument screen (every patch parameter, typed entry, audition) with undo.
- M11: the Arrangement and Pattern screens; the piano roll replaces the M7 step grid.
- M12: the Mixer screen and the built-in effects (EQ, filter, compressor, delay, reverb, drive).
- M12b: mouse support: clicks, drags (one undo step each) and the wheel on the Pattern, Arrangement, Instrument and Mixer screens.
- M13: percussion synthesis (pitch envelope, per-oscillator level envelopes and fixed frequencies), five drum presets, drum tracks with a factory kit and a step grid.
- M13b: effects on a drum pad or synth sound, and a pad's level, pan, mute and sends, on the Instrument screen's Channel page.
- M14: piano mode (`Ctrl-k`), MIDI keyboards, Insert mode (`i`), quantize (`Q`), recording with count-in and metronome (`r`), and `:export`.
- M15: autosave and recovery of unsaved changes, and a help overlay in scrolling pages that lists every key, `:` command and mouse gesture.
- M16: automation lanes, their panel on the Arrangement (keys and mouse), and `A` on a parameter of another screen.
- M17: unison, tempo-synced LFOs, pink noise, a second LFO, a mod envelope, 8 mod slots on the Instrument screen's Mod page, six presets that use them (two leads, two basses, two pads), and a ride cymbal.
- M17c: a plucked string as a second sound source, and the Clean, Crunch and Lead String presets.
- M17d: your own sounds and effect chains, saved as files that every song can use.
- M17e: a crash cymbal of its own in place of the crash made of oscillators, and a new snare.
- M18: `synth-gui`, a first window version with the Arrangement and the Mixer.

See [PLAN.md](PLAN.md) for the architecture, design decisions and milestones (M0 to M19).

## Mixer

The engine has a strip per track (trim, fader, pan with four pan laws, mute, solo, solo-safe, up to 8 inserts, up to 8 sends), up to 8 return buses, and a master chain: inserts, fader, then a brickwall limiter. The built-in insert effects are an EQ (high-pass, four bands, low-pass), a multimode filter, a compressor (with a sidechain key from another track), a delay, a reverb, a drive, a speaker cabinet, a chorus, a phaser and a tremolo. A track can be key-only (heard nowhere, feeding sidechains) and routing is rejected when it would form a cycle. Every strip and the master have peak, RMS and clip meters that a UI reads without missing a peak. The mixer is edited with `Edit`s (so it is undoable) and has a TUI screen (`4`): strips with eighth-block meters, a fader and gain-reduction column, insert and send rows, return buses, the pinned master and an insert editor panel. Keys are listed below.

## Layout

`presets/` holds the factory presets and `songs/` the demo song (RON, both embedded into the build).

```
crates/
  dsp/       pure DSP building blocks
  project/   song model, undo, timing, compile to Score
  engine/    synth, sequencer, mixer (strips, returns, routing, meters), effects (EQ, Filter, Compressor, Delay, Reverb, Drive, Cabinet, Chorus, Phaser, Tremolo), offline render
  audio-io/  cpal and midir device I/O (the only crate that touches them)
  app-core/  frontend-independent application logic
  tui/       terminal frontend (binary)
  frontend/  what the two frontends share (arguments, devices, folders)
  gui/       egui frontend (binary synth-gui)
presets/     factory patches (*.ron)
songs/       the demo song (*.song.ron)
```

## Installing

Packages for Linux on x86_64 and aarch64 are on the [Releases](https://github.com/juusolatva/synth/releases) page once a version is released, each with a `.sha256` file of its own. A package holds both programs, `synth` (terminal) and `synth-gui` (window), and in `licenses/` the licences of the libraries and fonts built into them:

```sh
sha256sum -c synth-*.tar.gz.sha256
tar -xzf synth-*.tar.gz
./synth-*/synth
```

They need glibc 2.39 or newer (Ubuntu 24.04, Debian 13, Fedora 40 and later) and the ALSA and PipeWire libraries, which most desktops have:

```sh
sudo dnf install alsa-lib pipewire-libs                    # Fedora
sudo apt install libasound2t64 libpipewire-0.3-0t64        # Debian/Ubuntu
```

`gh attestation verify FILE --repo juusolatva/synth` checks that this repository's release workflow built a package. On other systems, build from source.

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
cargo run --release -p tui -- --no-midi       # open no MIDI devices (:midi on opens them)
cargo run --release -p tui -- songs/demo.song.ron   # open a song (default: a new empty song)
```

The TUI opens on the Pattern screen (a piano roll; a new song has a 4-bar pattern and `:bars N` changes the length). It needs a terminal of at least 100x30. Keys (`?` shows the full list, generated from the keymap in `crates/app-core/src/default_keymap.toml`). The table is a summary; `?` lists every key. The help opens on `here`, what works where you are (long descriptions are cut there), and has a page for each set of keys, one for the letter keys of piano and Insert mode, one for the `:` commands and one for the mouse; those show every line whole.

| Keys | Action |
|---|---|
| Live | `Ctrl-k` piano mode on / off; on the Pattern screen `i` Insert mode and `Q` quantize (see Playing live below); `r` record / end the take, `Ctrl-t` metronome off / rec / on (see Recording below) |
| Pattern | `h j k l` cursor, `H L` one bar, `K J` octave, `Enter` toggle a note, `x` delete, `[ ]` velocity, `< >` shorter / longer, `, .` snap, `z Z` zoom, `Shift`+arrows move the note, `v` select (then `y` yank, `x` delete), `Ctrl-p` paste, `t` velocity lane |
| Instrument | `j k` row, `h l` coarse, `H L` fine, `0` default, `Enter` type a value, `a` audition, `p` patch picker, `{ }` pattern, `K J` audition octave, `m` Sound / Mod page, `f` Sound / Channel page, `w` save the sound (see Your own sounds below) |
| Mod page | the 8 mod slots: `j k` slot, `[ ]` column, `h l` `H L` change the cell, `0` default, `Enter` pick a name or type an amount, `x` clear the slot, `A` automate an amount, `m` back to Sound (see Mod slots below) |
| Channel page | the effects of the pad or synth sound, and a pad's level, pan, mute, choke group and sends: `j k` row, `h l` `H L` level, pan or send level or one choke group on, `0` 0 dB, centre or no group, `Enter` type a value, open an effect, add one or toggle mute, `i` add effect, `e` edit effect, `x` remove, `b` bypass, `<` `>` move, `m` mute, `S` add send, `p` pre/post, `R` new return with a reverb, `W` save the effects, `P` load saved ones, `a` audition, `K J` pad, `f` back. In the effect editor `j k` row, `h l` `H L` step, `0` default, `Enter` type a value, `b` bypass, `a` audition, `e` or `Esc` close |
| `Space` | play / stop (stop returns to the play start); `P` plays from the cursor; `Home` to the start (bar 1) |
| `Ctrl-l` | loop on / off |
| `p` | patch picker (Init, your own sounds, the factory presets and `Drum Kit`; on a drum track the pad's sound and `Synth track`); a preset with effects puts them on the sound's effect list, and one without takes away only effects still set as a preset brought them; `g` `G` first / last row, and on your own sounds `r` rename and `D` delete; `{` `}` switch pattern |
| Drum track | on the Pattern screen `h l` step, `H L` bar, `j k` pad, `K J` top / bottom pad, `Enter` toggle a hit, `x` delete, `[ ]` velocity, `Shift`+arrows move, `v` select, `Ctrl-p` paste; on the Instrument screen `K J` next / previous pad and `a` plays it |
| `u` / `Ctrl-r` | undo / redo |
| `1`-`4`, `Tab` | switch screen (Arrangement, Pattern, Instrument and Mixer) |
| `Ctrl-s` | save (like `:w`; needs a file name) |
| `F` | follow the playhead on / off |
| Mixer | `h l` strip; `J` `K` area (Level, Inserts, Sends); on Level `j k` the fader (1 dB, `Shift` 0.1), `H L` pan, `p` centre the pan, `0` 0 dB, `-` `=` trim, `Enter` type a value, `m` `s` mute and solo, `o` output to Master or key-only, `c` `C` clear the clip latch of the strip / of all; in Inserts `j k` pick, `a` add, `x` remove, `b` bypass, `<` `>` move, `e` or `Enter` edit, `S` sidechain key (compressor); in Sends `j k` pick, `a` add, `H L` level, `p` pre/post, `x` remove; `R` new return. The master fader is edited on the master strip (`j k`). In the insert editor `j k` row, `h l` coarse, `H L` fine, `0` default, `Enter` type a value, `b` `S`, `e` or `Esc` close |
| Arrangement | `h l` `H L` move the cursor by the snap / a bar, `j k` between tracks, `,` `.` snap, `z` `Z` zoom; `n` new clip, `N` new pattern and clip, `Enter`/`i` open, `x` delete, `d` duplicate, `c` set pattern, `S` split, `<` `>` move, `J` `K` to another track, `+` `-` resize, `m` mute the clip, `M` mute the track, `s` solo the track, `T` new track, `[` `]` loop start / end, `g` seek, `P` play from the cursor |
| Automation | `A` on the Arrangement opens the panel for the track under the cursor, and `A` on a sound row, a Mixer fader, effect or send, or in an effect editor makes a lane for that parameter. In the panel: `h l` `H L` cursor by the snap / a bar, `b` `w` previous / next point, `k j` value, `K J` fine, `Enter` type a value, `n` add a point, `x` delete it, `<` `>` move it, `c` hold or line, `{` `}` other lane, `a` choose a parameter, `m` lane off / on, `X` delete the lane, `,` `.` snap, `Esc` back to the clips, `A` close (see Automation below) |
| `:` | command line: `:w [PATH]` save (`:w PATH` refuses to overwrite another existing file; `:w! PATH` does), `:wq` (or `:x`), `:e [PATH]` / `:new` load a song or start a new one (refuse with unsaved changes; `:e!` and `:new!` discard), `:bpm N`, `:bars N` (pattern length, with its clip and loop), `:track` new track, `:deltrack` delete a track (the highlighted one on the Arrangement), `:trackname TEXT`, `:return [NAME]` new return, `:delreturn`, `:returnname TEXT`, `:panlaw 0|-3|-4.5|-6`, `:newpat [BARS]` new pattern and clip, `:clone` copy the pattern, `:name TEXT` rename the pattern, `:mouse [on\|off]` capture the mouse or give text selection back, `:midi [on\|off]` list the MIDI devices or turn MIDI off and on, `:octave [N]` (0-8) the octave of the `a` key, `:countin [0-4]`, `:metronome [off\|rec\|on]`, `:recq [on\|off]` and `:latency [MS\|auto]` (recording, see below), `:export` and `:export-cancel` (see Exporting below), `:gate MS` the audition gate, `:audio-restart` (`:ar`) rebuild the audio stream, `:q` (refuses with unsaved changes), `:q!` (quit and throw them away) |
| `?` | help: `Tab` `Shift-Tab` or `h` `l` turn the pages, `j` `k` `Ctrl-d` `Ctrl-u` `g` `G` or the wheel scroll, `?` `Esc` `q` close |
| `q` | quit, like `:q`: with unsaved changes it refuses and says so (`:w` to save, `:q!` to quit without saving) |
| `Ctrl-c` | quit at once, keeping unsaved changes in a recovery file (unlike `:q!`; see Autosave and recovery); while typing a command line or a value it cancels instead |

**Mouse.** The TUI captures the mouse by default (a hint at startup says so), which is why the terminal's own text selection does not work. `:mouse off` (or starting with `--no-mouse`) gives it back, `:mouse on` captures again, and `:mouse` alone shows the state. With capture off, some terminals (GNOME Terminal, kitty) turn the wheel on the alternate screen into Up and Down arrow keys, which then move the cursor or, on the Mixer, a fader. That is the terminal's doing, not the app's. Under tmux, `set -g mouse on` is needed for the mouse to reach the app. If a crash leaves capture on in your terminal, `reset` fixes it.

Every mouse action has a keyboard equivalent and the same undo step: a drag is one undo step (`u` returns it whole), a drag that ends where it began leaves no step, and `Esc` during a drag cancels it. Drags snap to the grid. The wheel and Ctrl-wheel do not move the cursor; the next key shows the cursor again. The mouse is ignored below 100x30, in the command line, in text entry and while the recovery question is open; in the help only the wheel works, and scrolls it.

| Screen | Mouse |
|---|---|
| Pattern | click: cursor (and leaves Visual); double click on an empty cell: add a note (like `Enter`); click on a note: cursor on it; right click on a note: delete (like `x`); drag a note: move it in time and pitch (the whole selection in Visual); drag from its last cell: resize (like `<` `>`); drag from an empty cell: rectangle select (Visual), or, inside the rectangle, move the selected notes; wheel: scroll pitch, Alt-wheel: scroll time, Ctrl-wheel: zoom at the pointer |
| Arrangement | click a lane: cursor and track; click a track header: select it; click the ruler: seek (like `g`); drag a clip: move it (also to another track); drag a clip's last cell: resize; drag a loop marker: set the loop edge (like `[` `]`); wheel: scroll tracks, Alt-wheel: scroll time, Ctrl-wheel: zoom |
| Automation panel | click the graph: put the cursor there (on a point if one is in that row, in that column or one beside it); double click: add a point with the value of that height; drag a point: move it in time and value (one undo step, `Esc` takes it back; without a change of row the value stays exactly); right click on a point: delete it (the last one takes the lane); click a lane's name: select the lane; the wheel scrolls and zooms as over the clips |
| Instrument | click a row: select it; press or drag on a value bar: set the value (the bar is 8 cells, so use `h l` or `Enter` for exact values); wheel: scroll the list; click `Sound`, `Mod` or `Channel` in the list's border: that page; on a drum track click `<` `>` in the header: previous / next pad |
| Mod page | click a cell: select it; click a selected name again: pick from the list; press or drag on an amount's bar: set it |
| Channel page | click a row: select it; click a `+ add` row: pick one; click the selected effect: open its editor, the selected mute row: mute, the selected choke group row: type a number; click `x`: remove, `on` / `bypassed`: bypass, `pre` / `post`: change the tap; press or drag on a bar: set the value; in the editor click a row to select it, `state` to bypass, `[x]` to close |
| Lists (sounds, effects, sends, key sources) | click an item: choose it; click outside: close the list; wheel: move the selection |
| Mixer | click a strip name: select it; drag a fader or the pan slider: set it (pressing the current position changes nothing); wheel: scroll the strips |

In the drum step grid a click adds or removes a hit (a double click counts once), a right click deletes it, and there is no dragging.

The wheel's scrolling also has keys: `Ctrl-y` and `Ctrl-e` scroll up and down, `Alt-h` and `Alt-l` left and right, none of them moving the cursor. Not built: clicks on the transport bar and the screen tabs.

### The window version

```sh
cargo run --release -p gui -- songs/demo.song.ron   # the `synth-gui` binary; the same options
```

It needs OpenGL and X11 or Wayland. It draws the Arrangement (with the automation panel) and the Mixer (with the effect editor), and the keys, the `:` commands and the mouse work as in the terminal; a click on a screen's tab opens it. Notes in piano mode last as long as you hold the key. The Pattern and Instrument screens say that they are only in the terminal version: their keys work, but to see them save the song and open it with `synth`. The close button is `q`, so it waits for unsaved changes to be saved.

### Unison, tempo sync and pink noise

These are rows of the Instrument screen's Sound list, on synth sounds and drum pads alike. They can be automated like other rows.

- **Unison.** `Unison` (1 to 8) under each oscillator plays that many copies of it, and `Uni detune` (0 to 100 cents, 15 unless set) says how far apart in pitch they are. `Uni spread` (0 to 1, 0.5 unless set), one for the whole sound, places the copies from left to right; at 0 they stay in the middle. Detune and spread do nothing with one copy.
- **Unison costs CPU**, since more voices are more work, most with spread and with big chords: many tracks of long chords with every oscillator at 7 or 8 copies can be more than a slow computer can play. The CPU figure in the transport line shows how close you are.
- **Tempo sync.** `Sync` in the LFO and LFO 2 sections gives that LFO's cycle a note length: `4/1` (four whole notes) down to `1/32T`, where `D` is dotted and `T` a triplet. The rate then follows `:bpm` and the `Rate` row says `synced`; the rate you set is kept for `Sync` `Off`. With `Retrigger` on, every note starts the cycle afresh. With it off, the LFO is locked to the song while it plays (count-in included), so it is on the beat wherever you start from, and runs on at the tempo while stopped. A loop that is not a whole number of cycles jumps where it wraps, and seeking or a new tempo can move the LFO under a sounding note.
- **Pink noise.** `Noise colour` `Pink` is darker than `White`, at about the same level.

### Mod slots

`m` on the Instrument screen shows the Mod page: 8 slots, each of which lets a source move a destination by an amount (-100 to 100 %), optionally scaled by a second source. `f` still goes to the Channel page. Drum pads have the slots too.

- **Sources:** `LFO 1`, `LFO 2`, `Amp env`, `Filter env`, `Mod env`, `Velocity` and `Key` (the note played). LFO 2 and the mod envelope act only through the slots; their rows are the `LFO 2` section and the `Mod attack` to `Mod release` rows of the Sound page.
- **Destinations, and what 100 % is:** pitch and each oscillator's pitch 12 semitones, cutoff 5 octaves, LFO rates 4 octaves, pulse width 40 %, resonance, levels, volume and pan the whole range.
- **Keys.** `j k` pick the slot and `[ ]` the column, `h l` `H L` change the cell, `0` sets its default, `Enter` picks a name from a list or takes a typed percent, and `x`, `Backspace` or `Delete` empties the slot in one undo step. In piano mode the letters play notes: up and down pick the slot and `[ ]` the column, left and right change the cell, and `Backspace` empties the slot.
- **What it says.** Below the table a sentence says what the selected slot does, another line says why it is not heard if it is not, and the fixed routings of the Sound page's `MOD` section are listed under "Always on".
- **Lanes.** Only amounts can be automated (`A`). Clearing a slot keeps its lane.

A song whose sounds use any of unison, the slots, LFO 2, the mod envelope, tempo sync or pink noise, or whose lanes move one, is saved as file version 5 or later, which older builds refuse to open. Other songs are saved as before.

### Distortion and cabinet

Both are effects like the others: on a track, a return or the master on the Mixer, or on a pad or synth sound on the Channel page. For a guitar-like amp, pick an `Amp` on a Cabinet, and put a Drive before it for more distortion. The sounds of the pedals and the amps were chosen by ear; the speakers' numbers are provisional, so how they sound can still change.

- **Drive.** `Mode` is `Tanh`, `HardClip`, `Overdrive`, `Distortion`, `Fuzz` or `OctaveFuzz`. The last four are pedals: filters and one or two clipping stages (the octave fuzz adds the octave above a single low note), whose tone moves with `Drive` too, and oversampling, which keeps the false tones that distortion makes on high notes low (4x up to a 50 kHz device rate, 2x up to 100 kHz, none above). `Tanh` and `HardClip` are not oversampled and sound as they did before. At high `Drive`, `Distortion` and `Fuzz` still leave some false tones on high notes: faint up to about 2.5 kHz, a little clearer with `Fuzz` on notes near 5 kHz. `Distortion` cuts the deep end before it clips, so a soft, round bass note stays nearly clean at little `Drive`. `OctaveFuzz` is made for low notes: at little `Drive` it is much quieter from about 880 Hz up and all but gone an octave above that, and more `Drive` brings back only part of them. A pedal expects the level of a synth sound as it comes, so a much quieter input distorts less. In a pedal mode `Mix` at 0 is not the input bit for bit, because the dry part goes through the same resampler.
- **Cabinet** (`CB`). `Type` is the speakers, `1x8`, `1x12`, `2x12` (open-back) or `4x12` (closed). `Mic position` goes from the middle of the cone (0) to its edge (1), `Low resonance` adds to the low bump or takes from it, and there are `Mix` and `Output`. `Amp` is `None` (as a new Cabinet has it), `Clean`, `Crunch` or `Modern`: tone controls and a gently clipping output stage before the speaker, independent of `Type` (they were chosen as Clean with the 2x12, Crunch with the 1x12 and Modern with the 4x12). A pedal before an amp drives it harder than a plain synth sound does; turn the pedal's `Output` down by about 6 dB for less. All of it is made of filters and curves, not of recordings or measurements of real gear.

A song with a Cabinet, or with a Drive in one of the pedal modes (also only in a lane), is saved as file version 7, which older builds refuse to open.

### Chorus, phaser and tremolo

Three effects that move the sound by themselves, used in the same places.

- **Chorus** (`CH`) adds one to four slightly detuned copies, `Stereo` spreads them. **Phaser** (`PH`) sweeps notches through the sound around `Center`; `Stages` and `Feedback` make them more and sharper. **Tremolo** (`TR`) moves the loudness up and down, or with `Mode` at `Pan` from side to side.
- `Rate` is the speed in Hz. With `Sync` at a note length the sweep follows the song's tempo and position instead, and the Rate row says so.

A song with one of these is saved as file version 8, which older builds refuse to open.

### Guitars

`p` offers `Clean Guitar`, `Crunch Guitar`, `Heavy Guitar` and `Lead Guitar`. Each is a synth sound with its effects, which land on the sound's Channel page (`f`), where they can be changed like any others. Loading one replaces the effects the sound had there, in one undo step, and the status line says what happened. Loading a preset without effects takes a preset's effects away again, unless you have changed them. Play the Heavy Guitar softly for dark, muted notes; on the Lead Guitar, notes that overlap slide into each other.

Three more guitars are played on a calculated string: `Clean String`, `Crunch String` and `Lead String`. They have a STRING section on the Instrument screen (decay, brightness, pick and pickup position, pick hardness, palm mute, beating, uneven picking, ringing strings and feedback) in place of the oscillators.

- **Chords.** Use the Clean String or the Crunch String. The other open strings ring along (`Ringing strings`).
- **Single notes.** The Lead String plays one note at a time. A held note gets vibrato and turns towards its octave (`Feedback`).
- **Bends, slides and hammer-ons.** On the Lead String, start the next note before the last one ends. The pitch glides there without a new pick. Let go of it while the first is still held and the pitch goes back. There is no pitch bend wheel.
- **Palm mute.** Turn up `Palm mute`, to about 0.6 to 1. For muted and open notes in one song, automate it with a lane, or use a second track with a muted copy of the sound.

A sound becomes a string only by loading a string preset. You can then change it and save it as your own. A song with a string sound is saved as file version 9, which older builds refuse to open.

### Your own sounds

`w` on the Instrument screen saves the sound you are editing under a name of your own: the track's synth, or on a drum track the current pad, with the effects on its Channel page. `p` then offers it in every song, marked `yours`. In that list `r` renames it and `D` deletes it. Saving over a sound and deleting one ask first.

On the Channel page `W` saves the effects alone, and `P` puts saved ones on the sound you are editing, in the place of those it has. That list renames and deletes in the same way.

- A song keeps its own copy, so changing, renaming or deleting a saved sound never changes a song.
- Loading one replaces the effects of the instrument, also when it was saved without any. One undo brings them back.
- The level, pan, mute, choke group and sends of a pad, and automation lanes, are not part of a sound.
- Each sound is a text file in `$XDG_CONFIG_HOME/synth/presets/`, or `~/.config/synth/presets/`, and each effect chain one in `chains/` beside it. You can copy files there from another machine; the list is read again each time it opens. A file that cannot be read is listed too, and `Enter` on it says why.

### Automation

A lane belongs to a track and moves one of its parameters over the song: a parameter of its sound (on a drum track, of one pad), its fader, pan or trim, a send level, or a parameter or the bypass of one of its effects. The master, the returns and pad or synth effect chains have no lanes, and neither has the voice count. A lane is a layer over the knob: the knob keeps its value, and without the lane, or with it off, the parameter is back there.

A new lane has one point at the start with the knob's value, so nothing changes until it is edited. A point moves in a straight line to the next one (logarithmic for frequencies), or holds until it. The panel takes the bottom third of the Arrangement, on the same time axis as the clips; the top row of the graph is the parameter's maximum and the bottom one its minimum. An `A` beside a knob, fader, pan or send says that it has a lane (dimmed: the lane is off).

Turning an automated knob is heard: the lane lets go of it and takes over again about a second after the last turn while the song plays, or when playback starts. Lanes follow the playhead also while the song is stopped. A song with lanes is saved as file version 4 or later, which older builds refuse to open.

### Autosave and recovery

While a song has unsaved changes, a copy of it is written in the background, at most about 10 seconds after a change. It is called a recovery file. Your song file is only written when you save.

If the program is killed or crashes, or the terminal window is closed, the next start on the same song finds the file and asks what to do with it: `Enter` recovers the changes (then `:w` saves them, and `:e!` goes back to the saved song), `D` deletes the file, and `Esc` or `q` leaves it for another time. `:e` asks the same about the song it opens. The undo history is not recovered.

- A saved song has its recovery file next to it: `my.song.ron.autosave-<numbers>`.
- A song that was never saved has it in `$XDG_STATE_HOME/synth/`, or `~/.local/state/synth/`; start without a file name to be asked about it.
- It is an ordinary song file, so you can also open it by hand.

The file is removed when you save, when you replace the song with `:e` or `:new`, and on `:q!`, which is the way to throw changes away. `Ctrl-c` also quits at once but keeps them: it is one key, so it does not destroy work. `q` and `:q` do not quit with unsaved changes.

### Playing live

**Computer keyboard.** `Ctrl-k` turns piano mode on; the status line says `PIANO C4`. `a w s e d f t g y h u j k o l p ; '` then play the edited track (`a` is C, the upper row the black keys, `ö` `ä` work as `;` `'`), and `z` `x` move the octave. On a drum track `a s d f g h j k l ; '` are pads 1 to 11. The mode stays on across screens and while the song plays; `Esc` leaves it. Other keys keep their meaning, including every Shift, `Ctrl` and `Alt` key, `Space`, the arrows and `1`-`4`; since `h j k l`, `u` and `p` are notes, move with the arrows and undo with `Esc` then `u`.

**Step entry.** On the Pattern screen `i` turns on Insert mode (`INSERT C4`). A piano key writes a note of one snap at the cursor and moves on; with `Shift` it stays, so type a chord as `A D` then `g`. `Backspace` steps back and deletes, the arrows move (Right is a rest), `z` `x` the octave, `Esc` leaves. It works in every terminal. `Q` moves note starts to the nearest snap line, for the selection or else the whole pattern.

**MIDI.** A connected MIDI keyboard plays the edited track, on any channel, with its velocity; plugging in and out is noticed, and the audio line says `MIDI`. `:midi` lists the devices, `:midi off` and `on` switch input for the session, and `--no-midi` starts without it. Only notes and "all notes off" are read: no sustain pedal, pitch bend or knobs. It needs the ALSA sequencer (`/dev/snd/seq`), which WSL2 does not have; `:midi` then says why. It has not yet been tried with real hardware.

**Terminal limits.** Holding a note needs key releases, which only kitty and other terminals with the kitty keyboard protocol report. Elsewhere (and often under tmux or screen) a synth key plays for the `:gate` length (at least 0.7 s on the first press) and key repeat extends it, a drum key is one short hit per press or repeat, and the app says so. In kitty, while piano mode is on, characters typed with AltGr (`[ ] { } @` and the like on a Nordic layout) do not arrive, and Caps Lock is not supported; the command line, help and pickers are not affected.

### Recording

`r` records the track you are editing from a MIDI keyboard or from piano mode (`Ctrl-k`). When the song is stopped it first counts in one bar (`COUNT 4`, `3`, ...) and then records from where the playhead is; while the song plays it starts at once. `●REC` in the transport line shows that it is running. `r` again ends the take and lets the song play on, `Space` ends it and stops.

To try it in a new song:

1. `Ctrl-k` for piano mode, then `r`.
2. After the count-in play a few notes. They appear in the clip under the playhead once it has passed them; where there is no clip, a new pattern `Take 1` is made.
3. A new song already loops its 4 bars (`Ctrl-l` turns the loop off and on): each time round adds to the notes already there, and you hear them on the next round.
4. `r`, then `Space`. Leave piano mode with `Esc`; `u` takes the last round away (without a loop, the whole take), `Ctrl-r` puts it back.

Notes keep the timing you played; `Q` on the Pattern screen straightens them afterwards, or `:recq on` snaps them to the Pattern snap while you record. On a drum track, keys without a pad are dropped. Saving, quitting, loading, seeking (`Home`, `g`, `P`) and deleting or changing the instrument of the track end the take first; if the audio device is lost, the notes already recorded stay.

| Command | Meaning | Default |
|---|---|---|
| `:countin 0` to `4` | bars of count-in from stopped | 1 |
| `:metronome off`, `rec`, `on` (`Ctrl-t` cycles) | no click, a click during count-in and recording, or whenever the song plays (`CLICK` in the transport line) | `rec` |
| `:recq on`, `off` | snap note starts while recording | off |
| `:latency MS` (0-1000), `auto` | how late your playing arrives; notes are moved that much earlier | `auto`, from the audio output |

These last for the session. Recording needs audio. If recorded notes sit late or early against the click, set `:latency` by ear. Recording has not yet been tried with a real MIDI keyboard.

### Exporting

`:export` renders the whole song to a 24-bit, 48 kHz stereo WAV next to the song file (`song.song.ron` gives `song.wav`) while you keep working. The options come first and the rest of the line is the path: `:export [loop] [16|24|32] [44100|48000] [PATH]`, where `loop` renders only the loop region and `32` is float. A song that was never saved needs a path, and the path must end in `.wav`. An existing file is only replaced with `:export!`, and only once the new one is complete. The status line shows the progress and then the length and peak level; `:export-cancel` stops it, and `q` and `:q` refuse while it runs (`:q!` and `Ctrl-c` cancel it). For a song with a crash the status line says `Preparing the crash` before the percentage. Muted and soloed tracks are exported as they sound, and the metronome is never in the file. The end of the song rings out until it is quiet, for at most 10 seconds (then it is faded out and the report says so).

### Make a drum loop

In a new song (`cargo run --release -p tui`):

1. `:track` then Enter: a new, empty track.
2. `p`, press `j` down to the last entry, `Drum Kit`, then Enter. The Pattern screen is now a step grid, in a new one-bar pattern `Drums 1` that repeats over the loop. The cursor is on the Kick, step 1; the top row is the Ride.
3. Kick on beats 1 and 3: `Enter`, then `l` eight times and `Enter`.
4. Snare on beats 2 and 4: `k` (up to the Snare), `H` (back to step 1), `l` four times, `Enter`, `l` eight times, `Enter`.
5. Closed hi-hat on every eighth: `k`, `H`, then `Enter` `l` `l` eight times.
6. `Space` plays it.

`3` opens the pad's sound (`K` `J` choose the pad, `a` plays it), and `4` the mixer, where the whole kit is one strip; a single pad's effects, level, pan, choke group and sends are on the Instrument screen's Channel page (`f`).

### The ride cymbal

The Basic Kit has it as its sixth pad (note 51, `h` in piano mode), and `p` offers `Ride` for any pad or synth track. Hits add to what already rings, so fast playing builds up a wash, and a harder hit is brighter as well as louder. Notes that start at the same moment, as a chord in a pattern does, count as one hit, and every key plays the same cymbal. It rings for several seconds; stop cuts it off with a short fade.

Only velocity, pan and trim act on it (and their lanes): pitch, pad tune, note length, envelopes, filter, LFOs, mod slots and unison do nothing. Shape its tone with an EQ on the Channel page (`f`).

A song with a ride sound is saved as file version 6 or later, which older builds refuse to open. A song made earlier keeps its kit of five pads; to add a ride there, put the `Ride` sound on a synth track.

### The crash cymbal

The Basic Kit's `Crash` (note 49, `g` in piano mode) is a calculated cymbal, with no samples, and `p` offers it for any pad or synth track. Hits ring over each other, up to eight at once; a hit on a cymbal that still rings comes in a little lower and pushes down what is there. A harder hit is brighter as well as louder. As on the ride, only velocity, pan and trim act on it, every key plays the same cymbal, and notes that start at the same moment count as one hit. Another pad of its choke group cuts it off, as a hand on the cymbal would (see Choke groups below); the factory kit puts the crash in no group. Stop fades it out.

The program calculates the sound ahead of playing, in the background, when a song with a crash is loaded or gets one: about a second of work on a fast desktop, longer on a slow machine. A crash hit in that time may sound a little different from the finished cymbal, or be silent. An export never does: it calculates what is missing first and says `Preparing the crash`.

### Choke groups

A hit on a pad cuts off what rings on the other pads of its choke group. Set a pad's group on its Channel page (`f` on the Instrument screen), on the `Choke group` row: `h l` step it, `0` is none, `Enter` types a number from 0 to 8. The line under it names the pads it shares the group with. A change counts from the next hit and can be undone; it is saved with the song.

In the factory kit the two hi-hats are in group 1 and every other pad in none. To grab a cymbal as a hand would, put it in a group with a pad you can spare and hit that pad very softly: any hit cuts the group off, at velocity 1 too. That hit is itself still heard, faintly or not so faintly, as its `Velocity sens` decides (on the Sound page): at 1 it is all but silent at velocity 1, while the factory hi-hats, at 0.6, stay clearly audible.

The factory snare is new too. Songs made earlier hold their own copies of the old crash and snare and sound as before; to get the new ones there, choose `Crash` or `Snare` for the pad with `p`. A song with the new crash, so also every song given a Basic Kit from now on, is saved as file version 10, which older builds refuse to open.

### Give the snare its own reverb

After the drum loop above:

1. `3` opens the Instrument screen on a pad; press `J` to move down to the Snare (`K` `J` choose the pad).
2. `f` shows its Channel page.
3. `i` opens the effect list; press `j` down to `Reverb` (four times), then Enter. Only the snare goes through it.

`Enter` on the new row opens the reverb's settings, and `u` takes it away again. A reverb on every pad costs CPU, so to put several drums in the same room use one shared reverb return: `R` on the Channel page makes one, then on each pad `S` and Enter send to it (`h` `l` set how much).

Without the TUI, `cargo run -p audio-io --example beep -- --gain-db -12 --seconds 2` plays a short arpeggio and prints stream statistics.

### Playing the synth from the keyboard

```sh
cargo run --release -p audio-io --example keyboard
```

`a w s e d f t g y h u j k o l p ; '` are a piano (`a` is C, the upper row holds the black keys; on a Nordic layout `ö` `ä` work as `;` `'`), `z` `x` shift by an octave, `1`-`4` pick the waveform (sine, triangle, saw, square), `5` toggles mono, `6` legato, `7` cycles glide, `8` toggles noise, `[` `]` move the filter cutoff a quarter octave down and up, `,` `.` the resonance by 0.05, `9` cycles the filter mode (LP, HP, BP, notch), `0` cycles the LFO-to-cutoff depth (0, 1, 2, 4 octaves) and `c` the filter-envelope depth (0, 2, 4 octaves), `v` loads the next preset (Init, then the factory presets in the order of the program's sound list, leaving out any with effects, which this example cannot play; the other keys then continue from the preset's values), `-` and `=` (or `+`) move the master fader down and up by 3 dB, Space is panic and Esc or Ctrl-C quits. In kitty (or another terminal with the kitty keyboard protocol) notes sustain while held and chords work. Elsewhere, and with `--no-kitty`, each press plays for a fixed gate (`--gate-ms`, default 300) that key repeat extends; tapping a key again within its gate only extends the note, so use a shorter gate for fast repeats. If the example is killed by a signal, run `reset` to restore the terminal. It takes the same `--host`, `--device` and `--buffer` options as the TUI.

### Rendering and playing a song

```sh
cargo run --release -p engine --example render -- [SONG.song.ron] [-o OUT.wav] [--rate N] [--depth f32|16|24] [--range song|loop] [--tail-s S]
cargo run --release -p audio-io --example play -- [SONG.song.ron] [--loop] [--host NAME] [--device ID] [--buffer FRAMES]
```

`render` is the same renderer as `:export`, without the app. It writes a WAV file (default `demo.wav` for the embedded demo song, 48 kHz, 32-bit float) and prints the duration, peak, render speed and counters. `--range loop` renders the loop region once, and the tail continues until the output stays below -80 dBFS for half a second, or a little longer than the longest delay time and deep slow tremolo cycle (at most `--tail-s`, default 10). Repeated renders on one machine are byte-identical. `play` plays the song through the audio device and shows the position, CPU load and xruns; it stops 2 s after the song end, or with `--loop` repeats the loop region until Ctrl-C.

## Checks (same as CI)

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
scripts/check-deps.sh             # enforces the crate boundaries from PLAN.md 2.1
python3 -m unittest discover -s scripts -p 'test_*.py'   # the smoke scripts' screen model
cargo build -p tui && scripts/smoke-tui.py   # starts the TUI in a pseudo-terminal, quits, checks the terminal is restored
scripts/smoke-tui.py --unplug                # the debug null device is lost and rebuilt
scripts/smoke-tui.py --with-audio            # same, but opening the real audio device (not in CI)
cargo test -p engine --release --test cpu_budget -- --ignored   # CPU budget gates (SYNTH_CPU_BUDGET, SYNTH_FX_CPU_BUDGET; see PLAN.md section 10)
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
