# Rust Music-Making App: Implementation Plan

Working title: `synth` (placeholder). Language: Rust. Frontends: ratatui first, egui later.

## 0. Verification status

Context7 was queried during the subsystem designs and was not re-queried for this revision. Versions are not pinned here, so use `cargo add` at M0. New mechanisms in this revision use only `std` (`fetch_max`, thread-local flags, `panic = "abort"`) and need no crate.

| Crate | Status |
|---|---|
| `cpal` (docs 0.17) | Verified: `build_output_stream(&cfg, data_cb, err_cb, None)`. `BufferSize::Fixed` is only a request. `SupportedBufferSize::{Range, Unknown}` exists. |
| `rtrb` | Verified: `RingBuffer::new(cap) -> (Producer, Consumer)`, `push` returns `Err(Full(v))`, `pop` returns `Err(Empty)`. |
| `ratatui` | Verified: `init()`/`restore()`, `run()` (0.30), `Canvas` with `Marker::Braille`/`HalfBlock`. |
| `crossterm` | Verified: kitty keyboard flags (`PushKeyboardEnhancementFlags`), `KeyEventKind::{Press, Repeat, Release}`, `supports_keyboard_enhancement()`, mouse capture. |
| `serde` | Verified: derive attributes `default`, `rename_all`, `alias`, and so on. |
| `ron` | Verified (docs show 0.12): `from_str`, `ser::to_string_pretty`. |
| `hound` | API verified (`WavSpec`, `WavWriter`, `finalize`). Version not confirmed. |
| `arc-swap` | Verified, but deliberately not used on the audio path. |
| `midir`, `egui`/`eframe`, `assert_no_alloc`, `arrayvec`, `proptest`, `criterion`, `rustfft`, `directories`, `tracing`, `toml`, `libm` | **Unverified.** Context7 had no match or was not queried. Check docs.rs and crates.io before depending on them. |

---

## 1. Overview, goals, non-goals

### Goals
- Make music on one machine, with a TUI first and an egui GUI later.
- **Synth**: sine, square, saw, triangle and noise oscillators, a TPT state-variable filter, two ADSRs, one LFO and fixed modulation routings. These build instrument patches (bass, lead, pad, then drums). The mod matrix and unison come after the song workflow works (M17).
- **Sequencer**: a horizontal timeline of clips on tracks. Clips reference reusable note patterns, and a piano roll edits the patterns.
- **Mixer**: one channel per track, plus return buses and a master bus. Each strip has gain, pan, mute/solo, inserts, sends and meters. The master chain ends in a limiter.
- Save and load projects, and export WAV faster than real time.
- The audio engine is a UI-agnostic library. Both frontends share one application-logic crate.

### Non-goals (v1)
- Plugin hosting (VST3/CLAP). Audio-clip recording and sample editing. Microtonal pitch. Notation. Network collaboration.
- Group/sub-buses, stem export, markers, time-signature changes, per-clip transpose and velocity scale, note probability, pattern audition mode.
- True-peak limiting, LUFS metering, sidechain, PDC and wavetable/FM synthesis (all v2).

### Language recommendation
| Option | Verdict |
|---|---|
| **Rust (chosen)** | No GC pauses, which suits a hard real-time callback. `cpal` is mature. Enums and serde fit the project model well, and ratatui and egui are first-class. The borrow checker enforces the "who owns what on which thread" discipline this design depends on. Cost: slower iteration, and DSP prototyping is less fluid. |
| C++ (JUCE) | Best-in-class audio ecosystem and plugin hosting. Heavier build setup, and memory safety is manual. Choose it only if plugin hosting is a top goal. |
| Python/Faust prototyping | Good for sketching DSP. Not suitable for the app itself (GIL and GC pauses in the callback). |
| C#/Java/Go | GC pauses and weak audio libraries. Not recommended. |

Prototype a filter or effect in Faust or Python if you like, then port it. The plan assumes Rust only.

---

## 2. Architecture

### 2.1 Crate layout (decided)
```
workspace/
  crates/
    dsp/        # pure DSP: osc, SVF, biquad, ADSR, Smoothed, db, delay line, limiter. No deps (optional libm).
    project/    # serde model of the song (Project, Pattern, Clip, PatchSpec, MixerModel),
                # shared ids/enums (ParamId, EffectKind), Edit + History (undo),
                # timing (frame_of), compile(&Project, sr) -> Score. No audio, no threads.
    engine/     # synth (voices, CompiledPatch, compile_patch), sequencer, mixer + effects, Engine::process,
                # command/event types, offline render. Depends on dsp + project. No cpal, no UI.
    audio-io/   # the ONLY crate that touches cpal: device enumeration, stream build, FtzGuard, EngineHandle creation.
    app-core/   # App, Action, Mode, UiModel, Keymap, ViewSnapshot, Outbox, worker thread, file IO. No ratatui/crossterm/egui.
    tui/        # (bin) ratatui + crossterm frontend
    gui/        # (bin, later) egui frontend
  presets/      # factory *.ron patches
```
Rules, checkable with `cargo tree`:
- `engine` never imports cpal or a UI crate. `app-core` never imports ratatui, crossterm or egui.
- The audio thread never sees `Project`. It sees only compiled data: `Arc<Score>` and boxed payloads (`CompiledPatch`, `Strip`, `dyn Effect`, `dyn Instrument`).
- Editable data (`PatchSpec`) and runtime data (`CompiledPatch`) are separate types. The UI edits specs. `engine::compile_patch(&PatchSpec, sr) -> CompiledPatch` is a **free function**, because `engine` cannot add inherent methods to a `project` type (orphan rule). It validates and clamps, and the result is boxed and shipped to the engine. Score compilation lives in `project` (`project::compile`).

### 2.2 Unified decisions (resolving subsystem differences)
| Topic | Decision |
|---|---|
| Sample rate | The device rate (44.1/48k). It is a constructor parameter everywhere. Never hardcode it. |
| Sample format | f32 internally. Convert to i16/u16 only at the cpal edge. |
| Audio buffers | Planar stereo `StereoBuf { l: [f32; 64], r: [f32; 64] }`. Interleave only at the output edge. |
| Control block | A fixed **64 frames**. The cpal callback can be any length, so a carry buffer handles remainders. **Commands and live-note events are drained only at internal 64-frame block boundaries**, never per callback, so output does not depend on callback size. A command takes effect at the first internal block rendered after it is seen, which is at most one callback plus 64 frames (about 1.3 ms at 48 kHz) after arrival. Parameter ramps and envelope ticks run per block. Filter coefficients update every 16 samples. |
| Master clock | An **integer song-position counter in frames (`i64`)**, advanced by the engine. It is negative during count-in. Ticks are derived from it and never accumulated. |
| Musical time | **PPQ = 960**. `Tick = i64` everywhere (model, compiled data, `Seek`, published playhead). `project::timing::frame_of(tick, &[TempoSeg]) -> i64` converts from each tempo segment's origin, so there is no drift. |
| Tempo | A tempo map in the types from day one. The v1 UI exposes one tempo. The time signature is a single value. |
| Event timing | The sequencer emits `TimedEvent { frame, ev }`, with `frame = frame_of(tick) - block_start` (integer, so it is identical for any callback size). Instruments split the block at event frames. Live input (UI keys, MIDI) is applied at frame 0 of the next internal block. |
| Who owns the clock | The transport and sequencer run **inside the audio callback**, on the same sample clock as the synth. |
| UI to engine | **One `rtrb` command queue with a single producer** (the UI thread, through the `Outbox`). MIDI uses its **own** single-producer `rtrb` live-note queue (producer: the midir thread), drained by the engine alongside the command queue. This gives zero extra latency and keeps both queues SPSC. The worker thread forwards through `std::mpsc` to the UI thread. Anything beyond one pointer is boxed into a payload struct, so `Command` is `!Copy` and at most 32 B. |
| `Outbox` (UI side) | All commands go through it. A failed push stays queued in order. `SetParam` coalesces per id in place. A new `SetScore` removes the older one and is appended at the tail. Structural and discrete commands (strip, insert, instrument, patch, transport, note-off, panic) are **never dropped**, and the queue is 4096 deep. Only live `NoteOn` from keys may be dropped when full. This removes any need for a resync protocol. |
| Engine to UI | (a) **Atomics** in `Arc<EngineShared>`: playhead, CPU load, xruns, stream-error flag, leaked count, meters. Peaks and load use `fetch_max` and the UI reads with `swap(0)`, so nothing is lost between UI reads. (b) An `rtrb` **event queue** whose only producer is the audio thread. `Event` is small and `Copy`, with no heap data. The audio side drops on `Full` and counts it. (c) An `rtrb` **garbage queue** returns retired values (policy in 2.5). |
| Stream errors | The cpal error callback runs on another thread (or the audio thread on some backends). It only stores an error code in `EngineShared::stream_error` (atomic), never pushes to a queue and never allocates. |
| Score delivery | `Command::SetScore(Arc<Score>)`. `arc-swap` is rejected because of drop-on-audio-thread and ordering races. |
| Note-offs | The **engine** owns note-off scheduling, with fixed-size active-note arrays. `Score` carries only note-ons with a length. Score swaps never leave stuck notes. |
| Source of truth | The UI-side `Project`. The engine is a mirror driven by commands (translation table in 4.4). The UI never reads engine DSP state. |
| Parameter ids | `ParamId(u32)` is defined once in `project::ids` and used by synth, mixer and automation (see 2.5). |
| Preset and project format | RON, with `#[serde(default)]` everywhere and an explicit `version`. |
| Limits (fixed at compile time) | 64 tracks, 16 voices per instrument, 8 returns, 8 inserts per strip. These keep the audio thread allocation-free. |
| Panics | Binaries build with `panic = "abort"`. A panic unwinding out of the audio callback into ALSA is undefined behaviour. The panic hook still runs before the abort, so it restores the terminal first. |

### 2.3 Thread model
```
  +----------------------+  Command (rtrb, 1 producer)    +-------------------------+
  | UI thread            | -----------------------------> | Audio thread (cpal cb)  |
  |  tui/gui + app-core  |                                |  Engine::process()      |
  |  Project, History,   |   +-- LiveNote (rtrb, 1 prod) ->|  drain cmds, sequencer, |
  |  Outbox, compile()   |   |                            |  synth, mixer, limiter  |
  |                      | <---- Event (rtrb) ----------- |  (no alloc/lock/block)  |
  |  ~30 fps draw        | <---- Garbage (rtrb) --------- |                         |
  |                      | <---- Arc<EngineShared> atomics|                         |
  +----+-----------+-----+   (meters, playhead, cpu,      +-------------------------+
       ^           |          stream_error)
 mpsc  |           | jobs (mpsc)
(worker|           v
 results)   +--------------------------------------------------+      +-----------+
            | Worker thread: save/load, WAV export (own Engine |      | midir cb  |--> LiveNote queue
            | instance), builds heavy objects, drops big data  |      +-----------+
            +--------------------------------------------------+
```
The `cpal::Stream` is kept on the main thread and dropped after the terminal is restored. The engine is moved into the data callback closure (`FnMut + Send + 'static`) and is never recovered. A rebuild creates a fresh `Engine` (2.6).

### 2.4 Data flow for one edit
```
user key -> Action -> App::dispatch
   -> Project.apply(Edit) -> (inverse, Dirty)      [undo entry pushed]
   -> Edit -> Command translation (table in 4.4)  -> Outbox
   -> compile dirty tracks -> new Arc<Score>        [UI thread, incremental per track]
   -> Command::SetScore(arc)  --rtrb-->  audio: swap, old Arc -> Garbage queue
audio callback, per 64-frame block:
   drain commands + live notes (bounded) -> sequencer.advance -> instruments.render(events)
   -> mixer.process -> master chain -> limiter -> safety clamp -> interleave/convert -> publish atomics
```

### 2.5 Engine API (what `app-core` sees)
```rust
// engine
pub struct EngineConfig { pub sample_rate: u32 }
pub struct EngineShared {                      // Arc; atomics only
    pub playhead_ticks: AtomicI64, pub playing: AtomicBool,   // derived from the frame counter; negative during count-in
    pub cpu_load_x1000: AtomicU32,             // fetch_max of (callback wall time / (frames/sr)); UI swap(0)
    pub xruns: AtomicU32, pub dropped_events: AtomicU32, pub leaked_garbage: AtomicU32,
    pub stream_error: AtomicU32,               // 0 = ok; set by the cpal error callback
    pub meters: MeterBank,                     // tracks[64], returns[8], master
}
pub enum Command {                             // size_of <= 32 B (asserted in a test): big payloads are Box<struct>
    SetScore(Arc<Score>), Transport(TransportCmd),
    NoteOn{track:u8,pitch:u8,vel:u8}, NoteOff{track:u8,pitch:u8}, Panic,
    SetParam{id: ParamId, value: f32},         // synth, strips, insert params, master
    SetPatch(Box<PatchSwap>),                  // {track, CompiledPatch}
    SetInstrument(Box<InstrumentSwap>),        // {track, Box<dyn Instrument>}; used by DrumKit (M13)
    AddStrip(Box<StripSwap>), RemoveStrip(StripRef),
    InsertEffect(Box<InsertSwap>),             // {strip, slot, Box<dyn Effect>}
    RemoveInsert{strip: StripRef, slot: u8}, MoveInsert{strip: StripRef, from: u8, to: u8},
    SetRoute{..}, SetSolo{..}, SetMute{..}, SetPanLaw(PanLaw), SetMetronome(bool),
}
pub enum TransportCmd { Play, Stop, Pause, Seek(i64), SetLoop(Option<(i64,i64)>) }
pub enum Event { RecordedNote{..}, ScoreAck(u64), TransportStopped, LoopWrapped, EventOverflow, XRun }  // Copy, no heap
pub enum Garbage { Score(Arc<Score>), Patch(Box<CompiledPatch>), Strip(Box<Strip>),
                   Effect(Box<dyn Effect>), Instrument(Box<dyn Instrument>) }

pub struct EngineHandle { cmd_tx, live_tx, evt_rx, garbage_rx, pub shared: Arc<EngineShared> }
// Engine::process(&mut self, out: &mut [f32] /*interleaved stereo*/) is the same call used by cpal AND offline export.
```
- **Garbage policy.** The audio thread never drops a heap value. Retiring a value means pushing it onto the garbage queue (1024 entries, drained every UI tick). Retiring `Arc<Score>` means the UI side frees any inner `Arc<TrackScore>` as last owner. If the queue is full, the value parks in a fixed `[Option<Garbage>; 16]` pending ring that is retried each block. If that is also full, the value is `mem::forget`-ed (leaked) and `leaked_garbage` is incremented. Every type that crosses the queue is wrapped in `Retire<T>`, whose `Drop` `debug_assert!`s it is not running on the audio thread (thread-local flag, see section 10). Hand-rolling this is preferred to adding a dependency.
- **`ParamId(u32)` layout** (owned by `project::ids`): `kind:4 | slot:8 | insert:4 | param:16`.
  - `kind` is Synth, TrackStrip, ReturnStrip or Master.
  - `slot` is the track or strip slot. It is 0 for Master.
  - `insert` is the insert slot index 0..7, or `0xF` for a parameter on the strip or synth itself.
  - `param` is the parameter index, and matches `Effect::set_param(u16, f32)`.
  - The monotonic `InsertId` lives only in the UI-side model (undo and selection identity) and never goes on the wire. `MoveInsert` swaps array positions, and the UI derives ids from current positions.

No strings or hashing on the audio path.

### 2.6 Audio I/O (`audio-io`)
- `cpal::default_host()`, with device enumeration for a picker and `--host/--device` flags. The device name and sample rate are persisted in app config, falling back to the default device.
- Request 2 channels. For more channels, write L/R to the first two and zero the rest. For mono, sum.
- Try `BufferSize::Fixed(256)` if `SupportedBufferSize::Range` contains it. Otherwise use `Default`. The callback length can vary, so the engine accepts any frame count and uses a 64-frame carry.
- Match on `SampleFormat` with a generic `build::<T: SizedSample + FromSample<f32>>`.
- The error callback only sets `stream_error`, and never panics. The UI polls it and offers a rebuild.
- **Rebuild** (device unplugged, rate change): drop the stream, then on the UI thread build a **fresh `Engine` and fresh queues from `Project`** at the new rate. That means recompiling patches, re-preparing effects, sending `SetScore` and seeking to the last published playhead before the stream starts. Sounding tails are lost, which is acceptable. The old engine is never recovered.
- `FtzGuard` sets FTZ/DAZ at the top of every callback (MXCSR on x86_64, FPCR on aarch64, behind `cfg`). It **saves the previous value and restores it on drop**, since the host owns the thread. aarch64 has a single FZ bit covering both. The offline render thread uses the same guard, so exports match live playback. Also add explicit `flush(x)` on recursive state as a fallback.

---

## 3. Synthesizer design

### 3.1 Instrument trait (boxed once at setup)
```rust
pub trait Instrument: Send {
    fn set_param(&mut self, id: ParamId, v: f32);
    fn render(&mut self, events: &[TimedEvent], out: &mut StereoBuf, n: usize); // adds into a mixer-owned buffer
    fn all_notes_off(&mut self);
}
```
`SynthInstrument` is the main implementation. `DrumKit` (a note-to-patch map with choke groups) is a different instrument type, installed with `Command::SetInstrument` at M13. The instrument renders into its strip's `input` buffer, which the mixer owns, so the mixer has no synth dependency.

### 3.2 Voices
- A fixed pool of 16 voices per instrument, allocated once as a `Box<[Voice]>`. Each voice has 3 oscillators (per-oscillator semitone and cents detune, no unison in v1), a white-noise source, an SVF, two ADSRs (amp, filter), 1 LFO and a pan.
- **Allocation (poly)**: take an idle voice. Otherwise steal the quietest releasing voice, then the oldest active voice. Retriggering the same note reuses its voice.
- **Click-free steal and retrigger**: the attack ramps from the current envelope level and never resets it to 0.
- **Mono/legato** (`voices = 1`): last-note priority with a note stack. Legato changes pitch only, with glide through `Smoothed`.
- Sustain pedal is v2.

### 3.3 Oscillators (`dsp`)
- Phase accumulator in `f64`, samples in `f32`. Clamp frequency to below 0.45*sr.
- **Saw and square use PolyBLEP**. Pulse width is clamped to 0.02..0.98. Triangle is naive for v1 (its harmonics fall off as 1/n^2).
- **Sine** is a 2048-entry table with linear interpolation, built once.
- **Noise**: white via xorshift32 with deterministic per-voice seeds and no `rand` on the audio path. Determinism makes renders bit-identical. Pink noise comes in M17.
- Pitch: `440 * 2^((note-69 + semis + cents/100 + mod)/12)`. Compute `exp2` per block and glide through `Smoothed`.
- Percussion features (`fixed_freq_hz`, per-oscillator `level_env`, `pitch_env`) arrive in M13. Unison, hard sync and FM are later or out of scope.

### 3.4 Envelopes
Exponential-approach ADSR with explicit per-stage targets:
- **Attack** aims at 1.2 and ends when the level reaches 1.0, then moves to Decay.
- **Decay** aims at `sustain - 1e-3` (never at 0) and ends when the level is within 1e-4 of sustain. It then holds at exactly sustain.
- **Release** aims at -1e-4 and goes `Idle` when the level is below 1e-4, which also kills denormals.

Coefficients are computed on parameter change. Minimum attack is 1 ms and minimum release is 2 ms. Note-off from any stage releases from the current level. Velocity: `amp = env * lerp(1, vel, vel_sens)`.

### 3.5 Filter
- Cytomic/Zavalishin TPT SVF, giving LP/BP/HP/Notch with `k = 2 - 2q` and `q <= 0.98`. Clamp cutoff to `0.49*sr` before `tan`.
- Coefficients update every 16 samples, with cutoff interpolated in the log domain.
- Cutoff modulation is in octaves: filter-env amount, LFO, keytrack (`keytrack * (note-60)/12`) and velocity.
- Optional `x/(1+|x|)` drive on the input. 12 dB/oct by default. A 24 dB cascade and a second filter are v2.
- The **same `dsp::{svf, biquad}` code** is reused by the mixer's EQ and Filter effects.

### 3.6 LFO and fixed routings
- One LFO per voice (sine, triangle, saw, square, S&H) with rate in Hz, optional retrigger and fade-in.
- Fixed destinations with amount fields on the patch: LFO to pitch (semitones), cutoff (octaves), amp (tremolo) and pulse width. The filter envelope has `filter_env_octaves`. Velocity has `vel_to_cutoff` and `vel_sens`. Keytrack is a field.
- Destination scales are fixed (cutoff 5 octaves per 1.0, pitch 12 semitones, pulse width 0.4). The UI shows amounts as ±100%.
- **Later (M17)**: an 8-slot `ModSlot { src, dst, amount, via }` matrix evaluated per control tick into a `ModBus` array, then a second LFO, a mod envelope, unison and tempo-synced LFOs. These are added as `#[serde(default)]` fields, so old presets still load, and the fixed routings then compile into default slots.

### 3.7 Patch model
```rust
// project crate: serde, human-editable, stable
#[derive(Serialize, Deserialize, Clone)] #[serde(default)]
pub struct PatchSpec { pub format_version: u32, pub name: String, pub voices: u8, pub legato: bool, pub glide_ms: f32,
    pub oscs: [OscSpec; 3], pub noise: NoiseSpec, pub filter: FilterSpec,
    pub amp_env: AdsrSpec, pub filter_env: AdsrSpec, pub lfo: LfoSpec, pub routing: FixedRouting,
    pub pan: f32, pub vel_sens: f32, pub trim_db: f32 }
// engine crate: pub fn compile_patch(&PatchSpec, sr: f32) -> CompiledPatch  (clamps all values, precomputes coefficients)
```
- Do not use `deny_unknown_fields`, so presets from newer versions still load partially. Units are in field names (seconds, Hz, dB, cents).
- Live knob tweaks go through `SetParam` with no recompile. Structural changes recompile and send `SetPatch(Box<PatchSwap>)`, and the old box returns through the garbage queue.
- Factory presets (`presets/*.ron`, via `include_str!`): Sub Pluck Bass, Saw Lead, Warm Pad. Kick, Snare and Closed/Open Hat arrive with M13.

### 3.8 Parameter smoothing
A one-pole `Smoothed` (5-20 ms) for synth parameters. The mixer uses per-block linear ramps (section 5.2). Smooth in the perceptual domain (octaves for cutoff, linear amplitude for gain). Discrete parameters (waveform, mode) switch immediately.

---

## 4. Sequencer and project model

### 4.1 Model (`project` crate, UI-owned)
```rust
pub const PPQ: i64 = 960;  pub type Tick = i64;
pub struct Project { meta, timing: Timing /*tempo map + one time signature*/, tracks: Vec<Track>, patterns: Vec<Pattern>,
    patches: Vec<PatchSpec>, mixer: MixerModel, loop_region: Option<LoopRegion>, next_id: u64 }
pub struct Track { id: TrackId, name, patch: PatchId, slot: Slot /*mixer+engine slot*/, clips: Vec<Clip>,
    automation: Vec<AutomationLane> /*M16*/, armed: bool, color: u32 }
pub struct Clip { id, pattern: PatternId, start: Tick, length: Tick, offset: Tick, muted }
pub struct Pattern { id, name, length: Tick, notes: Vec<Note> /*sorted (start,pitch)*/, swing: f32 }
pub struct Note { id: NoteId, start: Tick, length: Tick, pitch: u8 /*C4=60*/, velocity: u8 }
```
- **Pattern pool plus clips** (FL/Ableton style). Edits to a pattern appear in every clip using it. Duplicating a clip shares its pattern, and cloning a pattern is a plain "new pattern" copy.
- Clips on one track cannot overlap, which an edit validator enforces. For layering, use two tracks, which also means two mixer channels.
- Notes carry stable `NoteId`s (undo and selection use ids) and stay in a sorted `Vec` with `partition_point` range queries.
- **Swing is applied at compile time** on a fixed 1/16 grid (`g = PPQ/4`), never stored in notes. For a note-on whose grid index `i` is odd, `s' = s + swing * g * 2/3`. Note-offs preserve length.
- A track references its `Slot` (a stable mixer index). Display order is the `Vec` order, so reordering never touches the audio thread.

### 4.2 Compiled form
```rust
pub struct Score { tracks: Vec<Arc<TrackScore>> /*by slot*/, tempo: Vec<TempoSeg>, loop_region: Option<(Tick,Tick)>,
                   song_end: Tick, version: u64 }
pub struct TempoSeg { tick: Tick, start_frame: i64 /*for this sr*/, bpm: f32 }
pub struct TrackScore { events: Box<[ScoreEvent]> /*sorted by tick*/, automation: Box<[AutoLaneScore]> }
pub struct ScoreEvent { tick: Tick, pitch: u8, velocity: u8, len_ticks: u32 }   // note-on with a length
```
`project::compile(&Project, sr)` walks non-muted clips, repeats the pattern across the clip length, truncates at the clip end, then applies offset and swing. It is **incremental per track** (dirty bits, `Arc<TrackScore>` shared across scores). Compile on the UI thread, and move it to the worker only if profiling demands it. Drag edits rebuild at most every ~16 ms. A sample-rate change (stream rebuild) recompiles `TempoSeg::start_frame`.

### 4.3 Runtime sequencer (in the engine)
- State per track: a read cursor, an `ActiveNotes` fixed array (160 entries) and a pre-sized `Vec<TimedEvent>` (capacity 1024, cleared per block). Overflow drops the event and counts it. Preallocate for 64 tracks.
- `advance(n)` covers the song-frame window `[f0, f0+n)`. An event fires in the window when `frame_of(tick) < f0+n`, at `frame = frame_of(tick) - f0`. This is integer arithmetic, so positions are identical for any block or callback size. A note's off frame is `frame_of(tick + len_ticks)`. Ordering at the same frame is note-offs before note-ons.
- **Loop wrap**: the loop bounds are converted to frames. Split the block at `loop_end` (iteratively, at most 8 wraps per block), release sounding notes at the wrap, set the position counter to `loop_start` and re-seek the cursors with `partition_point`.
- **Score swap mid-play**: the position counter is unaffected, cursors are re-derived, and active notes keep their original end. Stop, seek and wrap send `AllNotesOff`.
- Transport: Stop sends AllNotesOff and lets effect tails run. A second Stop returns to bar 1. **Count-in** uses the negative position counter, so no separate pre-roll state is needed.
- **Metronome**: a 20 ms sine blip (1.5 kHz accent, 1 kHz otherwise) from a tiny dedicated voice, with beats taken from tick multiples of PPQ. It is routed post-master and pre-device, so it is never exported.
- **Automation** (M16): lanes are per track on the arrangement and use `ParamId` targets. Evaluate once per block and ramp over one block. While the user holds a knob, the engine ignores that lane's value.

### 4.4 Edits and undo
`Project::apply(Edit) -> Result<(inverse Edit, Dirty)>`. `Edit` covers notes, clips, patterns, tracks, timing, loop, automation, patch and mixer edits, and `Group(Vec<Edit>)`. `History` keeps labelled entries with coalescing (same key within 500 ms), a limit of 500, and a drag as one undo step. A property test applies a random edit and then its inverse, and asserts the project equals the original.

Every `Edit` has an explicit engine translation. Undo applies the inverse `Edit` and runs the same translation, so there is no diff mechanism.

| Edit | Command(s) |
|---|---|
| note, clip, pattern, timing, loop edits | `SetScore` (incremental compile) |
| add/remove track | `AddStrip`/`RemoveStrip` + `SetPatch` or `SetInstrument` + `SetScore` |
| patch knob | `SetParam` |
| patch structural change | `SetPatch` |
| strip gain, trim, pan, send level | `SetParam` |
| mute, solo, route, pan law | `SetMute`, `SetSolo`, `SetRoute`, `SetPanLaw` |
| insert add, remove, move | `InsertEffect`, `RemoveInsert`, `MoveInsert` |
| insert param, bypass | `SetParam` |

### 4.5 Live input and recording
- MIDI (`midir`, **unverified**: check the API first): the callback pushes into its own `rtrb` live-note queue, which the engine drains at the next internal block boundary (frame 0). It does not pass through the UI thread.
- Recording: with the transport rolling and a track armed, the engine tracks held notes (fixed `[Option<..>;128]`) and emits `Event::RecordedNote`. The UI quantizes if configured and commits **one `Edit::Group`**, so a take is one undo step. Recorded start = block-start position minus a user-set input-latency compensation. Loop recording overdubs the same pattern.

---

## 5. Mixer and mastering

### 5.1 Topology (fixed, no general graph)
Tracks send to returns (aux) and output to master. Returns output to master and have no sends, so cycles are impossible. Groups/sub-buses are v2: the `Output` enum starts with only `Master`, leaving room for `Group(u8)`. Invalid routes are rejected on the UI thread.

```
input -> trim -> [insert 1..8] -> pre-fader sends -> fader*mute_gain -> pan -> post-fader sends -> post meter -> master / return inputs
```

```rust
pub struct Strip { kind: StripKind /*Track|Return|Master*/, input: StereoBuf, inserts: [Option<InsertSlot>; 8],
    gain: Smoothed, trim: Smoothed, pan: Smoothed, mute: bool, solo: bool, solo_safe: bool,
    sends: [SendState; 8], mute_gain: Smoothed, meter_pre: MeterAcc, meter_post: MeterAcc }
pub struct Mixer { tracks: [Option<Box<Strip>>;64], returns: [Option<Box<Strip>>;8], master: Strip,
                   master_limiter: Limiter, any_solo: bool, pan_law: PanLaw, ... }
```
Strips are built on the UI thread and moved in with `AddStrip`. Processing runs tracks, then returns, then master. Tracks add directly into the `returns[*].input` and `master.input` fields, which are disjoint fields of `Mixer`, so there are no borrow problems.

### 5.2 Details
- Gain-like parameters ramp linearly across each 64-frame block. The model stores dB (floor -90, fader range -inf..+6) and converts to linear when a command arrives.
- **Pan law**: -3 dB constant power (`gl = cos(theta)`, `gr = sin(theta)`, `theta = (pan+1)*pi/4`), set per project (0, -3, -4.5, -6).
- **Mute/solo**: solo-in-place. `audible = !mute && !(any_solo && !solo && !solo_safe)`. Returns are `solo_safe` by default. Changes ramp over 5 ms through `mute_gain`.
- A silent strip with no active tails can be skipped (optional optimization).

### 5.3 Effects
```rust
pub trait Effect: Send {
    fn prepare(&mut self, sr: f32, max_block: usize);  // allocates, on the UI thread
    fn reset(&mut self);
    fn set_param(&mut self, id: u16, v: f32);          // RT-safe
    fn process(&mut self, buf: &mut StereoBuf, n: usize);
    fn latency(&self) -> usize { 0 }  fn tail_samples(&self) -> usize { 0 }  fn meter(&self) -> Option<f32> { None }
}
```
The trait is **frozen for v1**. Sidechain or plugin hosting would revise it, and that decision is open question 3. `EffectKind` (in `project`) is an enum, and `engine::create(kind, sr) -> Box<dyn Effect>` is the single constructor. Every effect declares `ParamDesc`s (name, unit, range, scale, step), so **both UIs render generic parameter controls with no per-effect UI code**. Saved state is `{kind, bypass, params: Vec<(u16, f32)>}`, where unknown params are ignored and missing ones take defaults. Bypass is a ramped crossfade, disabled for effects with latency.

Built-ins (shipped in stages, section 9):
1. **EQ** (M8): 4 bands plus HP/LP as RBJ biquads (f64 coefficients and state), and a **Filter** (TPT SVF).
2. **Compressor** (M12): feed-forward, stereo-linked, log-domain, soft knee, attack/release smoothing, makeup, dry/wet mix, GR meter.
3. **Delay** (M12): stereo, 4 s preallocated buffer, free time, feedback low-pass, smoothed fractional read. Ping-pong and tempo-sync are later.
4. **Reverb** (M12): Freeverb-style (8 combs, 4 allpasses per channel, lengths scaled by `sr/44100`, right channel offset by 23 samples). FDN is a later upgrade.
5. **Drive** (M12): tanh or hard clip, with tone filter and output compensation. Oversampling comes later.
6. **Limiter** (`dsp`, master, brickwall, **M1**): about 3 ms lookahead, sample-peak detection, min-filter plus boxcar smoothing, release smoothing, ceiling default -1 dBFS. **True-peak is v2**. A final NaN guard and clamp to ±1.0 follow it. That clamp protects the device and is not a mastering tool.

### 5.4 Mastering chain
Master inserts (typically EQ, then compressor), then the master fader, then the limiter, then the safety clamp. Export to 16/24-bit applies TPDF dither in the writer with a pinned seed. 32-bit float export has none. LUFS metering is v2.

### 5.5 Metering
`MeterBank` is an array of `MeterSlot` atomics (peak L/R, RMS L/R, clip count, GR dB, stored as f32 bits) inside `EngineShared`. The audio thread accumulates with plain floats in `MeterAcc` and publishes once per callback:
- **Peaks and GR** use `fetch_max` on the f32 bits. This is valid because they are non-negative floats, whose bit patterns order like integers. The UI reads with `swap(0)`, so the value is the true maximum since the last UI read and no peaks are lost between 30 fps reads.
- RMS uses the latest value, and clip count is a monotonic counter.

**The UI owns the ballistics**: peak hold of 1.5 s then a 20 dB/s fall, RMS smoothing of about 300 ms, and a clip latch triggered by a changed `clip_count`. A separate `rtrb` queue of fixed `[f32; 512]` chunks is reserved for future scope and spectrum views.

### 5.6 Gain staging
Internal f32 never clips. Patches are normalized to about -12 dBFS peak for a single note. Faders default to 0 dB. Aim for mixes peaking near -6 dBFS before the limiter, with a -1 dBFS ceiling. Faders above 0 dB show a distinct "over" colour.

### 5.7 Mixer in the project
`MixerModel { tracks, returns, master, pan_law, next_insert_id }` holds `StripModel`s (slot, name, trim, fader, pan, mute/solo flags, `Vec<InsertModel>`, sends). It lives in the `Project` and is the source of truth. On load, the loader builds `Box<Strip>` and `Box<dyn Effect>` values (create, prepare, apply params), then sends the commands before the stream starts. Edits emit matching commands (table in 4.4).

---

## 6. TUI design and GUI path

### 6.1 Structure
- `app-core::App` holds the `Project`, `History`, `EngineHandle`, `Outbox`, `UiModel`, worker handle, status line and live-input state. `App::dispatch(Action)` is the single input entry. `App::tick()` polls events, drains garbage, expires gated notes, updates meter ballistics and flushes the `Outbox`. `App::view() -> ViewSnapshot` gives renderers read-only data.
- `Action` is a semantic enum (move, zoom, place note, mute, adjust parameter, undo, transport, note key down/up, and so on). `Mode` is one of Normal, Insert, Visual, Command, Text. `Screen` is one of Arrangement, Pattern, Instrument, Mixer.
- **Geometry stays in model units** (ticks, semitones, dB). Each frontend converts to cells or pixels.
- `Keymap` is data (TOML via serde) with string keys: nested tables per mode, or `"mode.chord" = "action"` entries. A `HashMap<(Mode, KeyChord), _>` is built from it at load, because tuple keys cannot serialize to TOML. The help overlay is generated from it, so it cannot drift.

### 6.2 Event loop
A single thread at a fixed ~30 fps. Input is drained until the frame deadline, then `app.tick()`, then draw. The draw is skipped when idle and nothing is dirty (which matters over SSH). Live notes are dispatched at input time, so key-to-sound latency does not depend on the frame rate. MIDI bypasses this loop entirely (2.2). There is no async runtime. Install a **panic hook** that restores the terminal, pops the keyboard flags and signals the engine to fade out. With `panic = "abort"` the hook runs before the abort. Never `println!` while the TUI is up. Logging goes to a file from non-audio threads only.

### 6.3 Layout mock (120x36)
```
┌ SYNTH ─ song.ron* ──────────────────────────────────────────────────────────────────────────────────────────────┐
│ ▶ 003.2.1  00:08.4  128.0 BPM 4/4  LOOP[1.1-9.1]  SNAP 1/16  OCT 4  CPU 12%  xruns 0   L ▇▇▇▅  R ▇▇▇▄            │
├─[1 Arr]─[2 Pat]─[3 Inst]─[4 Mix]────────────────────────────────────────────────────────────────────────────────┤
│               │ 1         |2         |3         |4         |5         |6         |7         |8                   │
│ 1 Kick   M S  │ ▐██▌ ▐██▌ ▐██▌ ▐██▌        (clips: pattern name below, braille note preview inside)             │
│   ▇▇▅         │                                                                                                  │
│ 2 Bass   M S  │ ▐█████████████▌ ▐████████████▌                        ▐████████████████▌                        │
│   ▇▇▃         │ ▐ Bass A ▌▐ Bass B ▌                                                                             │
│ 3 Lead   M S  │                  ▐▄▀▄▀▄▀▄▀▄▀▄▌ ▐▄▀▄▀▄▀▄▀▄▀▌                                                      │
│ 4 Pad    M S  │                          ▐███████████████▌          ┃ playhead (reverse-video column)           │
├───────────────┴──────────────────────────────────────────────────────────────────────────────────────────────────┤
│ NORMAL  Arr  clip: Lead 1 (bar 3.1, 2 bars)      ?:help  :cmd                                                    │
└──────────────────────────────────────────────────────────────────────────────────────────────────────────────────┘
```

### 6.4 Screens
- **Arrangement**: 2 terminal rows per track (collapsible to 1). A header column holds the name, M/S and a mini meter. Default zoom is 120 ticks per column, so one 4/4 bar is 32 columns. Clip edges use eighth-block glyphs for 8x sub-cell resolution. Clip previews are braille mini piano-rolls written straight to the `Buffer`. The playhead is a full-cell column, and page-flip follow mode is toggled with `F`. Only visible clips are drawn (binary search).
- **Pattern / piano roll**: a piano-key column, one row per semitone, grid columns tied to the snap division, and a velocity lane (`▁..█`). Insert mode is tracker-style (key writes a note at the cursor and advances). A step-sequencer mode serves drum patterns, and a minimal version of it is the M7 vertical slice.
- **Instrument**: a generic list driven by `ParamDesc`, in sections (OSC, FILTER, ENV, LFO, FX) with a value bar and unit per row. Braille visualizations (computed on the UI thread, not from the audio) show an ADSR on a log time axis, the filter magnitude response, and a one-cycle waveform preview. `a` auditions a note.
- **Mixer**: 9-column strips with name, M/S, pan slider, fader and meter column, dB readout, insert slots and send levels, then returns and the master section. Meters are vertical with eighth-block glyphs (green below -12 dB, yellow up to -3 dB, red above), a peak-hold mark and a latching clip cell. `0` snaps a fader to 0 dB.
- The minimum terminal size is 100x30. An `--ascii` theme replaces the block glyphs.

### 6.5 Keybindings (vim-like modal; the keymap is data, so a non-modal scheme can be swapped in)
| Scope | Keys |
|---|---|
| Global | `Space` play/stop, `Enter` play from cursor, `Home` seek to start, `Ctrl-l` loop toggle, `[` `]` loop start/end, `1`-`4` screens, `Tab`/`Shift-Tab` focus, `?` help, `:` command (`:w :q :export out.wav :bpm 128`), `u` / `Ctrl-r` undo/redo, `Ctrl-s` save, `Esc` return to Normal |
| Movement | `hjkl`/arrows, counts (`4l`), `HJKL` page/bar/octave jumps, `gg`/`G`, `+`/`-` horizontal zoom, `Ctrl-+`/`Ctrl--` vertical zoom |
| Arrangement | `n` new clip, `i`/`Enter` open in Pattern, `x` delete, `y`/`p` copy/paste, `S` split at cursor, `>`/`<` move, `+`/`-` resize, `v` select, `m` mute, `s` solo |
| Pattern | `i` Insert (keyboard notes), `x` delete, `v` select, `Q` quantize, `[`/`]` velocity, `Shift-h/l` length, `,`/`.` grid |
| Instrument | `j`/`k` parameter, `h`/`l` coarse, `H`/`L` fine, `Enter` type value, `a` audition, `0` default |
| Mixer | `h`/`l` strip, `j`/`k` fader, `H`/`L` pan, `m`/`s`, `e` edit insert, `Ctrl-a` add insert, `c` clear clip latch |

Avoid `Ctrl-i`, `Ctrl-m` and `Ctrl-Shift-*`, which are ambiguous without the kitty protocol.

### 6.6 Playing notes from the computer keyboard
Two-row piano layout (`a w s e d f t g y h u j k`), `z`/`x` for octave, and a sticky piano mode on `Ctrl-k`. The layout is data, uses produced characters and is layout-aware. The same logic is first prototyped in the M2 `examples/keyboard.rs` (a minimal crossterm raw-mode program with the gate fallback below, and kitty release events when supported).
1. **Kitty keyboard protocol** when `supports_keyboard_enhancement()` is true. Push all three flags (`DISAMBIGUATE_ESCAPE_CODES | REPORT_EVENT_TYPES | REPORT_ALL_KEYS_AS_ESCAPE_CODES`) only while piano mode is active. Press sends NoteOn, Release sends NoteOff, and Repeat is ignored. Real sustain and chords work.
2. **Fallback**: NoteOn on press with a fixed gate (default 300 ms, `:gate`) extended by key repeats. Chords sustain only for the gate. Show a status-bar note.
3. **Step entry** needs no key release and works everywhere. This is the main composition path.
4. **MIDI hardware** is the real answer for expressive playing (M14).

tmux and screen can swallow the kitty protocol, so detect it at runtime and degrade.

### 6.7 Mouse (M15, optional)
Not in the first song-making slice. When added: mouse capture with a `:mouse off` toggle (it breaks terminal text selection), click to place the cursor or select a clip, wheel to scroll, and click on fader, pan or ruler. Hit-testing is a simple per-screen function in the renderer rather than a general `HitMap`. Keyboard parity is mandatory. Drags snap to the cell grid.

### 6.8 Path to the GUI (egui)
`gui` implements `eframe::App`. `update()` calls `app.tick()`, translates `egui::Event`s to the same `Action`s (real key-up events remove the gate fallback), and draws from `ViewSnapshot` with `egui::Painter` (rects, polylines, a custom fader). It calls `request_repaint_after(~16 ms)` while playing. The `project`, `engine`, `audio-io`, undo, keymap and live-input code are unchanged, and only drawing and native-input translation are duplicated. Milestone M18 is a spike (arrangement plus mixer) to prove the boundary. The egui API is **unverified**, so check it then.

### 6.9 Terminal application vs GUI application
| | **Terminal UI (ratatui)** | **GUI (egui)** |
|---|---|---|
| Advantages | Fast to build and iterate. Tiny dependencies and a single static binary. Works over SSH. Keyboard-centric workflow suits tracker-style composing. Low CPU and GPU use. Looks distinctive. Forces a clean engine/UI split, which pays off later. | Pixel-precise timeline, piano roll and sample-accurate drag editing. Real key-up events, so proper keyboard playing. Rich visuals: waveforms, spectrum, smooth meters, envelope and filter curves. Mouse-first workflow is familiar to DAW users. Easier discoverability. Native file dialogs. |
| Disadvantages | Cell-resolution editing (mitigated with eighth blocks and braille, but a ceiling remains). **Key release is unreliable** without the kitty protocol. Terminal-dependent glyph, colour and mouse quirks. Meters and playhead redraws depend on terminal bandwidth and emulator speed, and terminal latency is typically 5-20 ms. Weak for sample waveforms and spectrum. Chord keys are ambiguous. Not everyone finds it pleasant for long sessions. | Slower to build, with more UI code (custom widgets for faders, knobs and a timeline). GPU, windowing and font dependencies. egui is immediate-mode, so complex layouts need care. Heavier binary and more platform differences (Wayland, macOS, Windows). Idle CPU needs management with repaint throttling. |

Recommendation: TUI first. It validates the engine quickly, and the shared `app-core` makes the GUI an incremental addition rather than a rewrite.

---

## 7. Persistence and export

- **Project file**: `*.song.ron`, a `ProjectFile { format: "synth-project", version: u32, project: Project }`. It embeds patches and the mixer model. Floats round-trip exactly. All new fields use `#[serde(default)]`.
- **Versioning**: first deserialize a small `Header { format, version }` struct. serde ignores unknown fields by default, so the rest of the file is skipped. Then run `migrate_vN_to_vN+1` over old typed structs kept in `project::legacy::vN` (never delete them). An M5 test pins this behaviour against the real `ron` crate.
- **Atomic write**: write `*.tmp`, `fsync`, then `rename`. Autosave every 60 s while dirty to `.autosave`, with recovery on start (M15). Save runs on the worker for large projects.
- **Not saved**: transport position, undo history. UI view state is optional in a `ui` block.
- **Presets**: `PatchSpec` and `InsertModel`/`StripModel` as RON. Factory presets are embedded and user presets live in the config directory (`directories` crate, unverified).
- **Keymap and app config** (device, buffer size, theme): TOML.
- **Offline render** (WAV export, harness from M1, WAV writer from M6): the worker builds a fresh `Engine` from `Score`, with the metronome and live input disabled, wraps the loop in an `FtzGuard` and calls the same `process()` as live playback. It renders blocks of 512 frames until the song end, then keeps going until the master is below -80 dBFS for 0.5 s (max tail 10 s, configurable). It discards the limiter's initial latency samples. Progress is reported through an `Arc<AtomicU32>`. Noise and dither are seeded, so repeated exports on one machine are **bit-identical**.
- **Output** (hound): 32-bit float, or 16/24-bit int with TPDF dither. Always `finalize()`, via a drop-safe wrapper. Options: range (song, loop), sample rate, depth, tail length. Stem export is v2.
- External samples (a later audio-clip feature) are stored as paths relative to the project plus a content hash.

---

## 8. Crates and dependencies

| Crate | Purpose | Status |
|---|---|---|
| `cpal` | audio device I/O (`audio-io` only) | verified |
| `rtrb` | wait-free SPSC queues (commands, live notes, events, garbage) | verified |
| `serde` (derive) | model serialization | verified |
| `ron` | project/preset files | verified |
| `hound` | WAV export | API verified |
| `ratatui`, `crossterm` | TUI, input, kitty keyboard flags, mouse | verified |
| `toml` | keymap and config files | unverified |
| `midir` | MIDI input (M14) | **unverified** |
| `eframe`/`egui` | GUI (M18) | **unverified** |
| `arrayvec` | fixed-capacity vectors on the audio path (or hand-roll) | unverified |
| `directories` | config/preset paths | unverified |
| `tracing` + file appender | logging off the audio thread | unverified |
| `proptest` | undo and RON round-trip property tests | unverified |
| `rustfft` (dev) | alias/spectrum tests | unverified |
| `criterion` (dev) | benchmarks | unverified |
| `libm` (optional) | `no_std`-friendly math in `dsp` | unverified |

The allocation guard is a ~30-line custom `#[global_allocator]` keyed off a thread-local flag, so no dependency (`assert_no_alloc` is an unverified alternative). Deliberately avoided: tokio, `rand` on the audio path, `arc-swap`/`triple_buffer` on the audio path, a general audio-graph crate, `basedrop` (the garbage queue is hand-rolled, see 2.5).

---

## 9. Milestones

Sizes: S is up to about 1 day, M is 2-4 days, L is about 1-2 weeks. All are estimates. The first audible song workflow (M7) comes early, and the safety, guard and offline-render infrastructure comes before the features that need it.

| # | Milestone | Size | Done when |
|---|---|---|---|
| **M0** | Workspace, CI (`fmt`, `clippy`, `test`), `panic = "abort"` profile, panic hook and terminal guard skeleton | S | `cargo test` is green in CI and an empty ratatui app starts and quits cleanly |
| **M1** | **Sine beep, safe**: `audio-io` opens the default device and plays a sine. A `Command` over `rtrb` changes note and gain (`Smoothed`). 64-frame carry. `FtzGuard`. **`dsp::Limiter` plus NaN guard and clamp on the master from the start.** Thread-local allocation guard. Offline `Engine::process` harness. | S | You hear a sine at the commanded pitch with no clicks on gain changes. The output is identical for callback sizes 1, 17, 64 and 1021 in the offline test (commands queued before frame 0 or injected at 64-frame boundaries by the harness). The limiter never exceeds its ceiling on a full-scale sweep. The allocation guard is green over the process loop. |
| **M2** | Voice and oscillators: `Osc` (sine, saw/square PolyBLEP, tri, white noise), ADSR (per-stage targets), poly `SynthInstrument` with stealing, mono/legato/glide. `audio-io/examples/keyboard.rs`: a minimal crossterm raw-mode example with the gate fallback (and kitty release when available). | M | You can play poly chords from the keyboard with no clicks. Zero-crossing frequency tests pass. Stealing and legato tests pass. |
| **M3** | Filter and fixed modulation: TPT SVF with modes, keytrack, filter env, velocity routing, 1 LFO with fixed destinations | M | The SVF magnitude test passes (about -3 dB at cutoff). A resonant sweep sounds stable and has no NaN. |
| **M4** | Patch model: `PatchSpec` in `project`, `engine::compile_patch`, RON load/save, factory bass/lead/pad, `SetPatch` with the garbage queue and its full-queue policy | M | Presets load, and swapping a patch live causes no allocation or free on the audio thread (verified by the allocator guard). A forced full garbage queue leaks and counts instead of dropping. |
| **M5** | Project model and timing, no audio: `project` crate types, `frame_of`, `Edit` plus `History`, RON save/load with header probe, `compile` to `Score` | M | Undo round-trip and RON round-trip property tests pass. The header-probe test passes. Swing, clip looping and truncation golden tests pass. |
| **M6** | Sequencer core: transport, frame-based scheduling, active notes, `SetScore` and retire queue, loop wrap. WAV render (hound, fixed seed) with a `render` example. A hard-coded song plays and renders. | M | **Event frame positions are identical across block sizes 1/17/64/512/1021.** No stuck notes after a score swap, seek or wrap. The song renders to a WAV. |
| **M7** | **Thin vertical slice**: `tui` + `app-core` skeleton (`Action`, `Keymap`, `Outbox`), transport bar, one-pattern step grid, track patch picker (factory presets), play/stop/loop | M | You can toggle steps in the terminal and hear the loop, with CPU and xrun display live. The sequencer is exercised by ear. |
| **M8** | **Mixer core**: strips (trim, fader, pan law, mute/solo), returns with sends, master chain, `MeterBank` (`fetch_max` peaks), `Effect` trait with EQ/Filter insert, the mixer rows of the Edit-to-Command table | L | The solo/mute truth table passes (incl. solo-safe returns). The flat-EQ null test passes. A single-callback peak is observed by a UI-rate reader. |
| **M9** | **Engine hardening**: stream rebuild from `Project` (fresh `Engine`), `stream_error` flag handling, `--host/--device` and buffer selection, CPU-load measurement, `criterion` budget | M | An unplugged device recovers through a rebuild. The callback uses under 25% of its budget with 16 tracks and 4 inserts each (release). |
| **M10** | Full TUI shell and instrument screen: generic `ParamDesc` list, envelope and filter braille views, live audition with the fixed-gate fallback | L | You can edit a patch live in the terminal and hear the change. The meter and CPU display animate. |
| **M11** | Pattern editor (piano roll, velocity lane, grid/snap) and arrangement timeline (clips, ruler, zoom/scroll, follow, loop, seek), save/load in the UI | L | You can compose a multi-track 16-bar song entirely in the TUI, save it, reload it and get an identical result. |
| **M12** | Mixer screen (strips, eighth-block meters with ballistics, inserts and sends UI) and the remaining effects: compressor, delay, reverb, drive | L | You can add a reverb return and a master chain from the TUI. The reverb decays below -100 dB with no denormals, and the compressor static curve matches the formula. |
| **M13** | Percussion: `pitch_env`, per-osc `level_env`, `fixed_freq_hz`, `DrumKit` with choke groups, `SetInstrument`, kick/snare/hat presets | M | A drum loop plays through the mixer, and swapping a track between synth and drum instrument allocates nothing on the audio thread. |
| **M14** | Live input and recording: kitty piano mode, MIDI (own live-note queue), recording with count-in and quantize, export polish (tail detection, int depths, dither) | L | Held keys sustain in a kitty-capable terminal. A MIDI take records into a clip as one undo step. A repeated export is bit-identical on the same machine, and CI compares against the golden render with a tolerance (or a per-target hash of 16-bit output with the pinned dither seed). |
| **M15** | Polish: autosave and recovery, help overlay generated from the keymap, optional mouse support | M | Killing the app mid-edit recovers the project. Every binding appears in the overlay. |
| **M16** | Automation lanes | M | A filter-cutoff lane plays back identically across block sizes. |
| **M17** | Synth depth: unison, 8-slot mod matrix, second LFO and mod envelope, tempo-synced LFO, pink noise | M | Old presets still load. Alias-energy tests pass for unison. |
| **M18** | GUI spike: `gui` crate with egui (arrangement and mixer) reusing `app-core` | M | The same project plays and edits in both frontends with no changes to `engine`, `project` or `app-core`. |
| v2 | Groups/sub-buses, stem export, markers, time-signature changes, wavetable/FM, hard sync, 24 dB filter, true-peak limiter, LUFS, sidechain, PDC, arpeggiator, sustain pedal, plugin hosting, audio clips | | |

---

## 10. Testing strategy

- **DSP unit tests**:
  - Oscillator frequency by zero-crossing count.
  - PolyBLEP alias energy below a threshold (FFT via `rustfft`).
  - SVF magnitude at cutoff.
  - ADSR stage timings and per-stage end conditions.
  - Voice stealing, legato note stack, pitch accuracy.
  - dB round trips and a pan-law power sum.
  - Flat-EQ null test below -120 dB.
  - Limiter ceiling on random and swept signals.
  - Compressor static curve.
  - Reverb tail decay and no subnormals (`f32::is_subnormal`).
  - Bounded delay feedback at 100%.
- **Sample-accuracy invariant (the most valuable test)**: drive `Sequencer::advance` and full `Engine::process` with callback sizes 1, 17, 64, 512 and 1021 and assert identical event frame positions and identical output. Commands are queued before frame 0 or injected at internal 64-frame boundaries by the harness. Add loop-wrap and swap-mid-note tests (no stuck notes, no double triggers).
- **Project tests**: property tests for `apply`/inverse, note ordering invariants and `load(save(p)) == p`. Compile golden tests for swing, looping and truncation, and rejection of overlapping clips. A header-probe test for the RON version check.
- **Offline render golden tests**: render fixture songs (`tests/fixtures/*.song.ron`) through the real `Engine::process`. Repeated renders on one machine must be bit-identical. Cross-machine comparison uses a **tolerance** (for example max abs difference), or a per-target hash of integer-quantized output with the dither seed pinned, since float results can differ across CPUs (FMA, libm). Include a "render presets" example for manual listening.
- **Real-time safety**: a test-only `#[global_allocator]` guard that panics on alloc or dealloc inside the audio call. It checks a **const-initialized thread-local `Cell<bool>` set only by the audio/render loop**, so parallel `cargo test` threads do not trip it. It exists from M1 and wraps the offline render loop, including score swaps and patch swaps. Assert `size_of::<Command>() <= 32`. Every `Retire<T>` has a `Drop` that panics in debug builds when run on the audio thread. Add `debug_assert!(is_finite())` and a per-strip NaN guard.
- **Engine-mirror consistency**: a property test that applies random edits and undos, then asserts the engine's compiled mirror matches the project through the Edit-to-Command table.
- **Outbox**: tests for in-order retry, `SetParam` coalescing, tail-append of `SetScore`, and that structural commands are never lost under a full queue.
- **Benchmarks** (`criterion`): 16 voices, and 64 tracks with 4 inserts each, at 48 kHz and block 64. Budget under 25% of one core. CPU load is defined as callback wall time divided by buffer duration (`frames / sr`).
- **TUI**: render widgets into a `ratatui` test `Buffer` and snapshot them. Keymap-to-`Action` tests, including TOML round-trip of the keymap. A smoke test that starts the app against a null audio sink.

---

## 11. Risks and pitfalls

1. **The callback length varies** and the sample rate is device-defined. Never assume either, drain commands only at internal 64-frame boundaries, and recompute all coefficients from the actual rate.
2. **Anything that allocates, locks or frees in the callback.** That includes `Arc` and `Box` drops, `Vec::push` past capacity, and `println!`. Route drops through the garbage queue (with its pending-ring and leak policy) and use the allocator guard in CI. The cpal error callback must stay allocation-free too.
3. **Denormals** in filters, envelope tails, comb and delay feedback. Use FTZ/DAZ per callback (restored on drop, also on the export thread) plus explicit flushing and envelope termination.
4. **NaN poisoning**: clamp cutoff and Q before `tan`, and add a per-voice and per-strip NaN guard that resets state.
5. **Stuck notes** on score swap, seek or loop wrap, solved by engine-owned note-offs. Keep the `Panic` command.
6. **Command queue overflow** during fast knob drags. The `Outbox` coalesces `SetParam` per id and never blocks. Structural and discrete commands are queued and retried in order, never dropped, so no resync protocol is needed.
7. **TUI key-release limits.** Plan on the kitty protocol, the fixed-gate fallback and step entry. Some terminals and multiplexers differ, and there is no Windows legacy-console support.
8. **Clipping and gain staging.** The synth does not clamp, so rely on the master limiter and the final safety clamp (both present from M1), with sane default levels.
9. **PolyBLEP assumptions**: `dt < 0.5` and a pulse width clamp. Aliasing at very high notes with heavy drive remains audible (v2: oversampling).
10. **Stream rebuild** (device unplugged or sample-rate change) builds a fresh `Engine` from `Project`, recompiling patches and re-preparing effects. The old engine is never recovered. Test it (M9).
11. **Linux audio hosts**: ALSA by default, with PipeWire or JACK choices. Expose `--host`. Small buffers may xrun on a loaded desktop, so keep 256 as the default.
12. **Scope creep.** Mod matrix, unison, automation, MIDI and GUI each add large surface. The milestone order keeps the first song-making slice (M7, then M11) well before them.
13. **Drift between model and engine mirror.** Every `Edit` needs a correct inverse and a row in the Edit-to-Command table, so the property tests are mandatory.
14. **Terminal output hygiene.** The panic hook, no stray prints, and logging to a file. Mouse capture (M15) disables text selection, so document the toggle.
15. **Fixed capacity limits** (64 tracks, 160 active notes, 8 inserts) are deliberate. Raising them is easy but increases memory (about 1 KB of buffers per strip plus effect state).
16. **Panic in the callback.** Unwinding into ALSA is undefined behaviour, so release and dev binaries use `panic = "abort"` (tests still unwind).

---

## 12. Open questions for you

Only these block design. Everything else uses the defaults in this document (vim-like keymap, -3 dB pan law, stereo everywhere, sample-peak limiter, RON presets, single tempo, no overlapping clips, mouse after the first song, `DrumKit` at M13) and can be changed later.

1. **Platform**: Linux only, or also macOS and Windows? Windows affects key-release handling (no kitty on legacy console) and the audio backend choice.
2. **Terminal and SSH**: do you use a kitty-protocol terminal (kitty, WezTerm, Ghostty, foot, recent Alacritty), and does remote use matter? This sets the frame-rate default and how much to rely on live key release.
3. **Sidechain or plugin hosting (CLAP/VST3)**: needed soon or ever? Either one changes the frozen `Effect` trait and the routing, so it is cheaper to decide before M8.
4. **Samples and audio clips** (importing WAVs, a sampler instrument): in scope soon, or after the synth-only workflow is solid? This affects the project format and the `Instrument` set.
5. **Group/sub-buses**: cut from v1 here (tracks, returns and master only). Is that acceptable, or do you need them for submixes early?