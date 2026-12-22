# Rust Music-Making App: Implementation Plan

Working title: `synth` (placeholder). Language: Rust. Frontends: ratatui first, egui later.

## 0. Verification status

Context7 was queried during the subsystem designs and was not re-queried for this revision. Versions are not pinned here, so use `cargo add` at M0. New mechanisms in this revision use only `std` (`fetch_max`, thread-local flags, `panic = "abort"`) and need no crate.

| Crate | Status |
|---|---|
| `cpal` 0.18.2 | Used since M1. `build_output_stream(config, data_cb, err_cb, None)` takes `StreamConfig` by value; errors are one `cpal::Error` with `.kind()`; `Device::id()`/`description()` replace `name()`. The `pipewire` feature exists and `default_host()` prefers it. `BufferSize::Fixed` is only a request. |
| `rtrb` 0.4.1 | Used since M1: `RingBuffer::new(cap) -> (Producer, Consumer)`, `push` returns `Err(Full(v))`, `pop` returns `Err(Empty)`. |
| `ratatui` | Verified: `init()`/`restore()`, `run()` (0.30), `Canvas` with `Marker::Braille`/`HalfBlock`. |
| `crossterm` | Verified: kitty keyboard flags (`PushKeyboardEnhancementFlags`), `KeyEventKind::{Press, Repeat, Release}`, `supports_keyboard_enhancement()`, mouse capture. |
| `serde` 1.0.230 | Used in `project` since M4 (derive). Verified: derive attributes `default`, `rename_all`, `alias`, `transparent`, and so on. |
| `ron` 0.12.3 | Used in `project` since M4: `from_str`, `ser::to_string_pretty` with `PrettyConfig::new().depth_limit(3)`. |
| `toml` 1.2.3 | Used in `app-core` since M7 for the keymap file (checked with Context7): `toml::from_str::<T>(&str)` and `toml::to_string(&T)` with serde, errors implement `Display` with line and column. Tables `[normal.pattern]` deserialize as nested maps, so the keymap is read as `BTreeMap<mode, BTreeMap<scope, BTreeMap<chord, action>>>`. |
| `hound` 3.5.1 | Used in `engine` since M6: `WavWriter::new(writer, WavSpec)`/`create`, `write_sample` (`f32`, `i16`, `i32` for 24-bit), `finalize()` reports errors, and `Drop` still updates the header (errors ignored). `WavWriter` is not `Debug`, so `WavSink` implements it by hand, and `hound::Error` is mapped to `io::Error`. |
| `arc-swap` | Verified, but deliberately not used on the audio path. |
| `midir`, `symphonia`, `egui`/`eframe`, `assert_no_alloc`, `arrayvec`, `proptest`, `rustfft`, `directories`, `tracing`, `libm` | **Unverified.** Context7 had no match or was not queried. Check docs.rs and crates.io before depending on them. |

---

## 1. Overview, goals, non-goals

### Goals
- Make music on one machine, with a TUI first and an egui GUI later.
- **Synth**: sine, square, saw, triangle and noise oscillators, a TPT state-variable filter, two ADSRs, one LFO and fixed modulation routings. These build instrument patches (bass, lead, pad, then drums). The mod matrix and unison come after the song workflow works (M17).
- **Sequencer**: a horizontal timeline of clips on tracks. Clips reference reusable note patterns, and a piano roll edits the patterns.
- **Mixer**: one channel per track, plus return buses and a master bus. Each strip has gain, pan, mute/solo, inserts, sends and meters. The master chain ends in a limiter.
- Save and load projects, and export WAV faster than real time.
- The audio engine is a UI-agnostic library. Both frontends share one application-logic crate.

- **Platform: Linux only**, with kitty as the primary terminal. Remote use over SSH is not a requirement.
- **Sidechain compression** (M12): any compressor can key off another track.
- **Sampler instrument** later (M19), with the format and engine prepared for it now (section 3.9).

### Non-goals
- **Never**: plugin hosting (VST3/CLAP/LV2). The app stays self-contained, and every instrument and effect is built in.
- **v1**: macOS/Windows, audio-clip recording and sample editing, microtonal pitch, notation, network collaboration.
- **v1**: group/sub-buses, stem export, markers, time-signature changes, per-clip transpose and velocity scale, note probability, pattern audition mode.
- **v1**: true-peak limiting, LUFS metering, PDC, wavetable/FM synthesis, export formats other than WAV (section 7.3).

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
    dsp/        # pure DSP: osc, SVF, biquad, ADSR, Smoothed, db, delay line, limiter, FtzGuard. No deps (optional libm).
    project/    # serde model of the song (Project, Pattern, Clip, PatchSpec, MixerModel),
                # shared ids/enums (ParamId, EffectKind), Edit + History (undo),
                # timing (frame_of), compile(&Project, sr) -> Score. No audio, no threads.
    engine/     # synth (voices, CompiledPatch, compile_patch), sequencer, mixer + effects, Engine::process,
                # command/event types, offline render. Depends on dsp + project. No cpal, no UI.
    audio-io/   # the ONLY crate that touches cpal: device enumeration, stream build, EngineHandle creation.
    app-core/   # App, Action, Mode, UiModel, Keymap, ViewSnapshot, Outbox, worker thread, file IO, the `AudioBackend` trait and the audio supervisor (loss detection, rebuild, backoff). No ratatui/crossterm/egui/cpal.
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
| Control block | A fixed **64 frames**. The cpal callback can be any length, so a carry buffer handles remainders. **Commands and live-note events are drained only at internal 64-frame block boundaries**, never per callback, so output does not depend on callback size. A command takes effect at the first internal block rendered after it is seen, which is at most one callback plus 64 frames (about 1.3 ms at 48 kHz) after arrival. Parameter ramps run per block (stepped once, interpolated linearly inside it). Envelopes run per sample, because a 1 ms attack is shorter than a block (changed in M2). Oscillator pitch, glide and filter coefficients update every 16 samples. |
| Master clock | An **integer song-position counter in frames (`i64`)**, advanced by the engine. It is negative during count-in. Ticks are derived from it and never accumulated. |
| Musical time | **PPQ = 960**. `Tick = i64` everywhere (model, compiled data, `Seek`, published playhead). `project::timing::frame_of(tick, &[TempoSeg]) -> i64` converts from each tempo segment's origin, so there is no drift. |
| Tempo | A tempo map in the types from day one. The v1 UI exposes one tempo. The time signature is a single value. |
| Event timing | The sequencer emits `TimedEvent { frame, ev }`, with `frame = frame_of(tick) - block_start` (integer, so it is identical for any callback size). Instruments split the block at event frames. Live input (UI keys, MIDI) is applied at frame 0 of the next internal block. |
| Who owns the clock | The transport and sequencer run **inside the audio callback**, on the same sample clock as the synth. |
| UI to engine | **One `rtrb` command queue with a single producer** (the UI thread, through the `Outbox`). MIDI uses its **own** single-producer `rtrb` live-note queue (producer: the midir thread), drained by the engine alongside the command queue. This gives zero extra latency and keeps both queues SPSC. The worker thread forwards through `std::mpsc` to the UI thread. Anything beyond one pointer is boxed into a payload struct, so `Command` is `!Copy` and at most 32 B. |
| `Outbox` (UI side) | All commands go through it. A failed push stays queued in order. `SetParam` coalesces per id in place. A new `SetScore` or `SetRouting` removes the older unsent one of the same kind and is appended at the tail, except that a `SetScore` queued at or before a transport command stays where it is (a `Seek` converts its tick with the score installed before it; as built in M7). Commands from one `Edit::Group` are wrapped in `BatchBegin`/`BatchEnd`, and the engine never stops draining in the middle of a batch, so a group is never seen half-applied. Structural and discrete commands (strip, insert, instrument, patch, transport, note-off, panic) are **never dropped**, and the queue is 4096 deep. Only live `NoteOn` from keys may be dropped when full. This removes any need for a resync protocol. |
| Engine to UI | (a) **Atomics** in `Arc<EngineShared>`: playhead, CPU load, xruns, stream-error flag, leaked count, meters. Peaks and load use `fetch_max` and the UI reads with `swap(0)`, so nothing is lost between UI reads. (b) An `rtrb` **event queue** whose only producer is the audio thread. `Event` is small and `Copy`, with no heap data. The audio side drops on `Full` and counts it. (c) An `rtrb` **garbage queue** returns retired values (policy in 2.5). |
| Stream errors | The cpal error callback runs on another thread (or the audio thread on some backends). It only stores an error code in `EngineShared::stream_error` (atomic), never pushes to a queue and never allocates. Fatal codes (`DeviceNotAvailable`, `StreamInvalidated`) are sticky: nothing overwrites them until the UI rebuilds the stream with a fresh `EngineShared`. Informational codes overwrite each other (display only, never rebuild) and the UI clears one with `acknowledge_stream_error`. The allowlist of fatal codes is `classify_error` in `audio-io` (cpal `DeviceNotAvailable` and `StreamInvalidated`, plus `HostUnavailable` mapped to `StreamInvalidated`); `ResourceExhausted` maps to `RealtimeDenied`, everything else to `Other`. A stream that dies without raising an error is caught by the stall watchdog in `app-core` (`frames_rendered()` flat for 2 s, armed after the first advance or 5 s after open, ignoring UI-thread gaps over 250 ms). |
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
  |  ~60 fps draw        | <---- Garbage (rtrb) --------- |                         |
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
The `cpal::Stream` is kept on the main thread and dropped after the terminal is restored. The engine is moved into the data callback closure (`FnMut + Send + 'static`) and is never recovered. A rebuild creates a fresh `Engine` (2.6). The old stream is closed on the UI thread (`AudioBackend::close`, never in the error callback, because ALSA's `Drop` joins its worker) before the new one is opened, and the old `EngineHandle` is dropped after that.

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
    SetPatch(Box<PatchSwap>),                  // {track, SynthPatch}; Command is PartialEq but no longer Clone (M8: SetRouting and the swaps own boxes)
    SetInstrument(Box<InstrumentSwap>),        // {track, Box<dyn Instrument>}; used by DrumKit (M13)
    AddStrip(Box<StripSwap>), RemoveStrip(StripRef),
    InsertEffect(Box<InsertSwap>),             // {strip, slot, Box<dyn Effect>}
    RemoveInsert{strip: StripRef, slot: u8}, MoveInsert{strip: StripRef, from: u8, to: u8},
    SetRouting(Box<RoutingTable>),             // outputs, sidechain map, track processing order (5.8)
    SetSolo{strip: StripRef, on: bool}, SetMute{strip: StripRef, on: bool}, SetSoloSafe{strip: StripRef, on: bool},
    SetPanLaw(PanLaw), SetMetronome(bool) /*not built*/,
    SettleMixer,                               // PR #6: ends a mixer setup batch; snaps every strip's mute and pan ramps and the master fader to the end state of solo, mute, routing and pan law (no opening-audio leak from strips installed before a soloed one). Live solo/mute presses never send it and still ramp
    BatchBegin, BatchEnd,                      // brackets the commands of one Edit::Group
}
pub enum TransportCmd { Play, Stop, Pause, Seek(Tick) }   // no SetLoop: the loop is Score::loop_region, so the SetLoop edit is a SetScore (4.4)
pub enum Event { RecordedNote{..}, ScoreAck(u64), TransportStopped, LoopWrapped, EventOverflow, XRun }  // Copy, no heap. Built in M6: ScoreAck, TransportStopped, LoopWrapped
pub enum Garbage { Score(Retire<Arc<Score>>) /*M6*/, Patch(Retire<Box<PatchSwap>>) /*M4*/,
                   StripSwap(..), Strip(..), InsertSwap(..), Effect(..), InstrumentSwap(..), Instrument(..),
                   Routing(Retire<Box<RoutingTable>>) }   // M8, as built: every variant wraps its payload in Retire

pub struct EngineHandle { cmd_tx, live_tx, evt_rx, garbage_rx, pub shared: Arc<EngineShared> }
// Engine::process(&mut self, out: &mut [f32] /*interleaved stereo*/) is the same call used by cpal AND offline export.
```
- **Garbage policy.** The audio thread never drops a heap value. Retiring a value means pushing it onto the garbage queue (1024 entries, drained every UI tick). Retiring `Arc<Score>` means the UI side frees any inner `Arc<TrackScore>` as last owner. If the queue is full, the value parks in a fixed `[Option<Garbage>; 16]` pending ring that is retried each block. If that is also full, the value is `mem::forget`-ed (leaked) and `leaked_garbage` is incremented. Every type that crosses the queue is wrapped in `Retire<T>`, whose `Drop` `debug_assert!`s it is not running on the audio thread (thread-local flag, see section 10). Hand-rolling this is preferred to adding a dependency.
  - **As built (M4, `engine::garbage`).** The queue is an `rtrb` `RingBuffer<Garbage>` of `GARBAGE_QUEUE_CAPACITY` = 1024, the `Engine` owns the producer and `EngineHandle` the consumer. `GARBAGE_PENDING` = 16 parked values live in a fixed ring (`[Option<Garbage>; 16]`), retried oldest first at the start of every block before commands are drained; while any value is parked, new ones queue behind it so the order is kept. A value that fits nowhere is `mem::forget`-ed and counted (`EngineShared::leaked_garbage()`). `EngineHandle::collect_garbage() -> usize` pops and drops everything on the UI thread; the UI must call it regularly (`App::tick`, the keyboard example's loop). Only `Garbage::Patch` exists so far; later milestones add variants. Dropping the `Engine` itself (never on the audio thread) drops parked values normally.
  - **As built (M6).** `Command::SetScore(Arc<Score>)` and `Command::Transport(TransportCmd)` exist (`Score` derives `PartialEq` so `Command` still does). `Garbage::Score(Retire<Arc<Score>>)` carries the replaced score, and also a rejected one. The engine-to-UI event queue is an `rtrb` `RingBuffer<Event>` of `EVENT_QUEUE_CAPACITY` = 256 (producer on the audio thread, consumer in `EngineHandle::poll_event(&mut self) -> Option<Event>`); when it is full the event is dropped and `EngineShared::dropped_events()` is incremented. Only `ScoreAck(version)`, `TransportStopped` and `LoopWrapped` exist yet; `RecordedNote`, `XRun` and `EventOverflow` come with later milestones. New `EngineShared` accessors: `playhead_ticks()` (published once per block from the frame counter, negative during a count-in), `is_playing()`, `dropped_notes()` (sequencer overflow, see 4.3), `dropped_events()`, `rejected_scores()`.
  - **`SetScore`.** A score whose tempo list is empty, or whose `tempo[0].sample_rate` differs from the engine's, is not installed: it is retired at once and `rejected_scores` is incremented (no ack; the old score keeps playing). Otherwise, if the tempo map differs, the position and play start are carried over by musical position (the sub-tick fraction is kept; an equal map leaves them untouched), and the cursors are re-derived from the current position (active notes are kept), the previous `Arc` is retired through the garbage queue, and `Event::ScoreAck(score.version)` is pushed. Dropping the `Engine` itself (UI thread) drops its current score normally.
- **As built (M8), engine API.** `Engine::bare(config)` has no strips and no instruments; `Engine::new`/`with_patch` are `bare` plus a default track strip and a `SynthInstrument` in slot `INSTRUMENT_TRACK` (0), as a convenience for examples and tests (`build::mixer_commands` removes that slot again when the project has no track there, so a rebuilt engine equals a bare one). `Engine::mixer_state() -> MixerState` (`engine::state`, allocates, tests only) reports every target value after the engine's clamp. `engine::build` is the only code that turns a project into commands: `mixer_commands(&Project, sr)`, `mixer_commands_from(&MixerSnapshot, sr)`, `resync_commands` (also removes every unused slot), `track_commands`, `strip_swap`, `insert_swap`, `instrument_swap`, `routing_command`. A maximal project (64 tracks x 8 inserts x 8 sends, 8 returns) fits the command queue. `SetParam` with NaN is dropped by the handler and infinities are clamped (one rule for synth, strips, inserts and master).
- **Batches (as built, M7).** `Command::BatchBegin` and `Command::BatchEnd` exist. `Engine::drain_commands` applies at most `MAX_COMMANDS_PER_BLOCK` commands per block, except that once a `BatchBegin` has been popped it keeps draining until the matching `BatchEnd`, so a batch is never split across blocks even when it starts just before the limit. The `Outbox` publishes a batch with one `EngineHandle::send_batch` (rtrb `write_chunk_uninit` + one commit), so the audio thread sees all of it or none and a block can never start between `BatchBegin` and `BatchEnd`; the consumer-side rule above then only covers the 64-command limit. The extra drain is capped at `COMMAND_QUEUE_CAPACITY` and ends at an empty queue, so a `BatchEnd` that never arrives neither spins nor allocates. A `BatchBegin` inside a batch and a `BatchEnd` outside one do nothing. Live-note events past `MAX_COMMANDS_PER_BLOCK` in one block are dropped as before, so batches should hold scores, patches and transport commands, not notes. The `Outbox` (`app-core`) pushes a batch only when `EngineHandle::free_slots()` covers all of it. Tests: `send_batch_queues_all_or_nothing`, `free_slots_counts_the_room_exactly`, `a_batch_straddling_the_block_limit_lands_in_one_block`, `a_batch_that_starts_after_the_limit_waits_whole`, `a_batch_without_an_end_drains_to_the_empty_queue`.
- **`SetPatch` ordering.** Live note events of a block are collected at frame 0 (2.2). When `SetPatch` for `INSTRUMENT_TRACK` is drained, the engine first hands every event collected so far to `Instrument::handle` in order and clears the list, then calls `Instrument::set_patch`, then retires the box. So "note-on, `SetPatch`, note-on" runs in that order, which is the same as the frame-0 semantics because nothing renders in between. `SetPatch` for another track is ignored (until M8) but its box is still retired. Applying a patch uses the live-change path: a changed voice count releases held notes, sounding notes keep playing with the new settings, smoothed values glide, so a level-only swap does not click.
- **`ParamId(u32)` layout** (owned by `project::ids`): `kind:4 | slot:8 | insert:4 | param:16`.
  - `kind` is Synth, TrackStrip, ReturnStrip or Master.
  - `slot` is the track or strip slot. It is 0 for Master.
  - `insert` is the insert slot index 0..7, or `0xF` for a parameter on the strip or synth itself.
  - `param` is the parameter index, and matches `Effect::set_param(u16, f32)`.
  - **As built (M8).** `project::ids::strip::*`: `FADER_DB` 0, `TRIM_DB` 1, `PAN` 2, `SEND_LEVEL_DB_BASE` 0x10 (+ return slot), `SEND_PRE_BASE` 0x20 (+ return slot; 0 = post-fader), master only `LIMITER_CEILING_DB` 0x30 and `LIMITER_RELEASE_MS` 0x31. `insert::BYPASS` = 0x8000 (0 = active). Insert parameters use the effect's own `ParamDesc` index. Constructors: `ParamId::{track_strip, return_strip, track_insert, return_insert, master_insert}`.
  - `InsertId` is not built: inserts are addressed by position (their array index), which is why the Outbox has a coalescing barrier (4.4). `MoveInsert` moves array positions, and the UI derives positions from the current project.

No strings or hashing on the audio path.

### 2.6 Audio I/O (`audio-io`)
- **Linux only.** Fedora runs PipeWire, which holds the ALSA `default` device. Order of preference:
  1. cpal's native **`pipewire`** host feature (confirmed in cpal 0.18.2, used since M1). With it, `cpal::default_host()` picks PipeWire when it is running and falls back to ALSA. Needs `pipewire-devel` and libclang for bindgen (`clang-libs` on Fedora).
  2. Otherwise the ALSA host with the **`pipewire`** bridge device, not `default` and not `hw:`.
  3. The **`jack`** feature (works with PipeWire's JACK layer) as an option for low-latency setups.
- **Fedora build prerequisites**: `alsa-lib-devel` (always), `pipewire-devel` (`pipewire` feature), `dbus-devel` (`realtime-dbus`), `pipewire-jack-audio-connection-kit-devel` (`jack`).
- Consider cpal's `realtime-dbus` feature (rtkit via D-Bus) to give the audio thread real-time priority without root. Needs `dbus-devel`.
- `cpal::host_from_id`/`available_hosts`, with device enumeration for a picker and `--host/--device` flags. The device choice is persisted in app config once a config file exists (deferred: M9 has no config file, so `--host/--device/--buffer` are command-line only). `--list-devices` prints `id | name | default | rate | buffer range`, and the `id` column can be pasted into `--device`.
- Request 2 channels. For more channels, write L/R to the first two and zero the rest. For mono, sum.
- Try `BufferSize::Fixed(256)` (`--buffer N`, valid 16..=8192) if `SupportedBufferSize::Range` contains it. Otherwise use `Default`; a `Fixed` that cpal rejects as `UnsupportedConfig` is retried once with `Default`, and the status line says so (`buffer default (requested N unsupported)`). PipeWire: `Fixed(n)` is a latency request (`node.latency = n/rate`), the callback size is not guaranteed. ALSA: `Fixed(n)` means period n with buffer 2n. `DeviceChanged` only occurs for default-device streams. The callback length can vary, so the engine accepts any frame count and uses a 64-frame carry.
- Match on `SampleFormat` with a generic `build::<T: SizedSample + FromSample<f32>>`.
- The error callback only sets `stream_error`, and never panics. The UI polls it and offers a rebuild.
- **Rebuild** (device unplugged, rate change; built in M9). The tui calls `App::supervise_audio(&mut dyn AudioBackend)` once per frame. On a fatal stream error or a stall the state becomes `AudioState::Recovering` (banner `AUDIO LOST` with reason, attempt, retry time and last error). The supervisor first captures the resume point (last published playhead, and whether it was playing), calls `backend.close()` on the UI thread, drops the old handle, then opens a **fresh `Engine` and fresh queues** at whatever rate the device now runs at, re-sends the master fader, runs the full `sync_engine` (patches, effects, `SetScore`), then `Seek`s and, if allowed, `Play`s. Sounding tails, held notes and meters are lost, which is acceptable; xruns are carried so the total stays cumulative; the count-in is skipped on resume. The engine has a single play start, set by every `Seek`, so the resume `Seek` replaces it: after a rebuild during playback, Stop returns to the position where the stream was lost, not to where playback began (the engine cannot restore it separately). The old engine is never recovered.
  - Retry: the first attempt is immediate; after the n-th failure wait 250, 500, 1000, 2000, 4000 ms, then 5000 ms forever. Attempts 0-3 use the requested host/device/buffer, 4-5 the default device of the same host, then the system default, with the requested device retried whenever `failures % 4 == 0`. An output the user chose explicitly (`--device` or `--host`) is **pinned**: recovery only ever retries it and never falls back to a default output (user decision 2026-12-16; falling back to whatever the default is would be annoying). Without an explicit choice the fallback is never silent: the status names it, and playback does not auto-resume on a fallback (press play). A fallback stays until `:audio-restart` (`ar`) retries the requested device. A rebuilt stream lost within 10 s of attaching keeps its failure count (flapping guard).
  - Both ALSA and PipeWire `Drop` join their worker without a timeout, so a wedged host could freeze the UI during `close` (risk 11).
- `dsp::denormal::FtzGuard` sets FTZ/DAZ for the duration of every `Engine::process` call (MXCSR on x86_64, FPCR on aarch64, behind `cfg`), so live playback and offline export both get it without the caller doing anything. It **saves the previous value and restores it on drop**, since the host owns the thread. aarch64 has a single FZ bit covering both. Because the guard is inside `Engine::process`, exports match live playback. Also add explicit `flush(x)` on recursive state as a fallback.

---

## 3. Synthesizer design

### 3.1 Instrument trait (boxed once at setup)
```rust
pub trait Instrument: Send {
    fn set_param(&mut self, id: ParamId, v: f32);
    fn render(&mut self, events: &[TimedEvent], out: &mut StereoBuf); // one 64-frame block, adds into a mixer-owned buffer
    fn all_notes_off(&mut self);
    fn handle(&mut self, event: NoteEvent);               // M4: apply one event now, as a frame-0 event of the next render
    fn set_patch(&mut self, patch: &SynthPatch) {}        // M4: live patch swap; default no-op (drum kits)
}
pub struct TimedEvent { pub frame: u16 /*0..64*/, pub event: NoteEvent }
pub enum NoteEvent { On { pitch: u8, vel: u8 }, Off { pitch: u8 }, AllOff, Param { id: ParamId, value: f32 } }
```
Blocks are always 64 frames, so `render` has no length argument (changed in M2). Live parameter changes travel in the event list as `NoteEvent::Param`, so a parameter change and the notes around it are applied in the order they were sent (for example "voices = 1, then note-on"). **As built (M8):** every track has its own strip and instrument. Notes, live events and synth parameters are addressed by track slot; a slot without an instrument ignores them, and `SetInstrument` installs (or replaces) the instrument of a slot.
`SynthInstrument` is the main implementation. `DrumKit` (a note-to-patch map with choke groups) is a different instrument type, installed with `Command::SetInstrument` at M13. The instrument renders into its strip's `input` buffer, which the mixer owns, so the mixer has no synth dependency.

### 3.2 Voices
- A fixed pool of 16 voices per instrument, allocated once as a `Box<[Voice]>`. Each voice has 3 oscillators (per-oscillator semitone and cents detune, no unison in v1), a white-noise source, an SVF, two ADSRs (amp, filter), 1 LFO and a pan.
- **Allocation (poly)**: take an idle voice. Otherwise steal the quietest releasing voice, then the oldest active voice. Retriggering the same note reuses its voice.
- **Click-free steal and retrigger**: the attack ramps from the current envelope level and never resets it to 0.
- **Mono/legato** (`voices = 1`): last-note priority with a 16-note stack. Releasing the top key returns to the newest key still held. Glide applies only between overlapping notes (a note after all keys are up starts at its own pitch). Legato changes pitch only; without legato an overlapping note retriggers the envelope from its current level. Changing the voice count live releases every held note.
- **Pan** on the patch uses a balance law (centre is unity on both sides, panning turns one side down), so a centred patch keeps its level. The mixer's pan laws (5.2) are separate.
- **Level**: one full-velocity voice playing one full-level sine peaks at `VOICE_GAIN` = 0.25 (-12 dBFS) before trim.
- Sustain pedal is v2.

### 3.3 Oscillators (`dsp`)
- Phase accumulator in `f64`, samples in `f32`. Clamp frequency to below 0.45*sr.
- **Saw and square use PolyBLEP**. Pulse width is clamped to 0.02..0.98, and the pulse's DC offset is removed (like an AC-coupled analog output), so a narrow pulse still peaks near `2 - 2*min(pw, 1-pw)` (1.96 at 0.02): the offset goes, the peak does not shrink. One-sample edge spacing holds only below about 0.02 times the sample rate. Triangle is naive for v1 (its harmonics fall off as 1/n^2). Every waveform starts at a rising zero crossing at phase 0 (except a pulse narrower or wider than 0.5, which starts at its DC offset `1 - 2*pw`), and a voice starting from silence resets its phases, so notes start without a step. Pulse width is a continuous parameter and is smoothed like the levels. Measured in M2: PolyBLEP alias energy is about -28 dB against -12 to -14 dB naive for a 2.3 kHz saw or square at 48 kHz.
- **Sine** is a 2048-entry table with linear interpolation, built once.
- **Noise**: white via xorshift32 with deterministic per-voice seeds and no `rand` on the audio path. Determinism makes renders bit-identical. Pink noise comes in M17.
- Pitch: `440 * 2^((note-69 + semis + cents/100 + mod)/12)`. Compute `exp2` per block and glide through `Smoothed`.
- Percussion features (`fixed_freq_hz`, per-oscillator `level_env`, `pitch_env`) arrive in M13. Unison, hard sync and FM are later or out of scope.

### 3.4 Envelopes
Exponential-approach ADSR with explicit per-stage targets:
- **Attack** aims at 1.2 and ends when the level reaches 1.0, then moves to Decay.
- **Decay** aims at `sustain - 1e-3` (never at 0) and ends when the level is within 1e-4 of sustain. It then holds at exactly sustain.
- **Release** aims at -1e-4 and goes `Idle` when the level is below 1e-4, which also kills denormals.

Coefficients are computed on parameter change. Stage times are full-range: attack is 0 to 1, decay is 1 to sustain, release is 1 to -80 dB (a release from a lower level is shorter). The level runs in `f64` per sample, because with 30 s stages the last steps of a decay are below `f32` resolution. With sustain 0, the voice goes idle at the end of the decay (plucks free their voice). Minimum attack is 1 ms and minimum release is 2 ms. Note-off from any stage releases from the current level. Panic uses a 30 ms full-range release. Velocity: `amp = env * lerp(1, vel, vel_sens)`, smoothed over 5 ms so a steal or retrigger at a new velocity does not jump.

**As built (M10).** `dsp::adsr::shape(params, hold_s, points) -> ShapeInfo` steps a real `Adsr` at the display-only rate `SHAPE_RATE_HZ = 2000.0` (note-on, attack and decay, hold, note-off, until idle or 30 s) and writes a curve on a log time axis from 1 ms to the total length. `shape_to(params, hold_s, axis_end_s, points)` does the same on an axis that ends at `axis_end_s` if that is longer (the curve reads 0 after its end); `ShapeInfo` stays the curve's own. `ShapeInfo` reports `total_s`, `hold_start_s`, `release_start_s` and the number of steps (at most 60k per curve). It needs no engine sample rate. The Instrument screen uses it for the amp and filter envelope views.

### 3.5 Filter
- Cytomic/Zavalishin TPT SVF (`dsp::svf`), 12 dB/oct, with `k = 2 - 2q` and `q <= 0.98`. Cutoff is clamped to `10 Hz..0.49*sr` before `tan`. Coefficients are computed in `f64`, stored as `f32`. `set()` never touches the state, so coefficient changes never click.
- Outputs: LP = `v2`, BP = `k*v1`, HP = `x - k*v1 - v2`, Notch = `x - k*v1` (= LP + HP). **BP is normalized to unity gain at the centre** for every resonance, so resonance never boosts a band-pass. LP gain at cutoff is `1/k`, so `q = 1 - sqrt(2)/2` (Butterworth) gives -3.01 dB.
- **Drive** (0..1, 0 is an exact bypass): the input goes through `s(g*x)/s(g)` with `s(x) = x/(1+|x|)` and `g = 1 + 9*drive`. It is unity at `|x| = 1`, boosts small signals by `1+g` and bounds the output by `(1+g)/g`.
- NaN guard: a non-finite state resets both states and that sample is 0.
- **Control rate**: the voice sets the coefficients every 16 samples (at `i % 16 == 0` of the block, so the result does not depend on how a block is split). The cutoff is summed in octaves: `log2(base_hz)` (smoothed in the log domain like the gains) `+ filter_env_level * filter_env_oct + lfo * lfo_to_cutoff_oct + keytrack * (pitch - 60)/12 + vel_to_cutoff_oct * velocity`, where `pitch` includes glide but not LFO vibrato and velocity is 0..1. Then `exp2`. Resonance is smoothed too. Mode, drive and LFO shape switch immediately and never reset the state.
- A voice starting from idle resets the filter state, the filter envelope and (with retrigger) the LFO, and runs its first control tick on its first rendered frame even when that is off the 16-frame grid (the later ticks stay on the grid), so no frame uses the coefficients of an earlier note. That first tick covers only the frames up to the next grid tick, and the LFO and fade clock advance by that span. A stolen or retriggered sounding voice keeps its filter state and its current coefficients until the next grid tick. The filter envelope is triggered and released together with the amp envelope and advances per sample.
- Signal flow per sample: `(oscs * levels + noise) -> filter -> * amp_env * velocity * tremolo -> pan/trim`.
- **As built (M10).** `dsp::svf::magnitude(MagnitudeQuery { mode, cutoff_hz, resonance, freq_hz, sample_rate }) -> f32` gives the linear gain at one frequency from the same prewarped `g`, `k` and clamps as `Svf::set`; drive is ignored. `dsp::svf::response_db` fills log-spaced points from 20 Hz to `min(20 kHz, 0.49*sr)`. Tests compare it with a sine measured through `Svf::process` for all four modes (within 0.2 dB). The Instrument screen draws it with the cutoff marked.
- A 24 dB cascade and a second filter are v2. The **same `dsp::{svf, biquad}` code** is reused by the mixer's EQ and Filter effects.

### 3.6 LFO and fixed routings
- One LFO per voice (`dsp::lfo`): sine, triangle, saw, square, S&H. Rate is 0.01..50 Hz (NaN gives the minimum), plus optional retrigger and fade-in. The phase is `f64` in 0..1 and advances at the control rate, and `next()` returns the value at the current phase and then advances, so after a reset the first value is the phase-0 value. Output is bipolar, -1..1. Shapes: sine `sin(2 pi p)`, triangle 0 at p=0 rising to 1 at 0.25, -1 at 0.75; saw `2*frac(p + 0.5) - 1` (rising, 0 at p=0, jumps at p=0.5); square +1 for `p < 0.5` else -1; S&H a new uniform value from the seeded xorshift32 at every wrap and on reset.
- The LFO seed is the voice index plus a constant, so it differs from the voice's noise. With retrigger, a note start (and an enveloped retrigger) resets the phase. Otherwise the LFO free-runs while the voice renders (still deterministic). **Fade-in** is linear over `fade_s` from the note start (legato changes do not restart it), applied to the LFO output (for tremolo, to its depth).
- Fixed destinations with amount fields on the patch, **in native units** (the UI may show them as +-100% of the range): `filter_env_oct` (-5..5 octaves), `lfo_to_pitch_semis` (-12..12 semitones), `lfo_to_cutoff_oct` (-5..5 octaves), `lfo_to_amp` (0..1), `lfo_to_pw` (-0.4..0.4, added to the width, then clamped to the oscillator's range) and `vel_to_cutoff_oct` (-5..5 octaves). Keytrack is `filter.keytrack` (0..1) and the top-level `vel_sens` is the amp velocity law. Pitch modulation is added with the detune and does not affect glide.
- **Tremolo**: the gain is `m = 1 - lfo_to_amp * fade * (0.5 + 0.5*u)` with the raw (unfaded) LFO value `u` and `fade` in 0..1, so `0 <= m <= 1`, amount 1 swings fully once faded in (u = 0 gives `1 - amount/2`), and the fade scales the depth, so a fading-in tremolo starts at `m = 1`. The other destinations use `lfo * fade`, which is the same thing for the bipolar ones. It is evaluated per control tick and interpolated linearly across the frames up to the next tick (a voice starts at `m = 1`).
- Defaults: the lead patch is a low-pass at 2 kHz, q 0.2, keytrack 0.5, filter envelope 5 ms / 0.4 s / 0.3 / 0.3 s with `filter_env_oct = 2`, `vel_to_cutoff_oct = 1`, a 5 Hz sine LFO with all LFO routings at 0. `SynthPatch::sine()` has an open filter (cutoff 20 kHz, q 0, no keytrack, envelope or velocity routing).
- **Later (M17)**: an 8-slot `ModSlot { src, dst, amount, via }` matrix evaluated per control tick into a `ModBus` array, then a second LFO, a mod envelope, unison and tempo-synced LFOs. These are added as `#[serde(default)]` fields, so old presets still load, and the fixed routings then compile into default slots.

### 3.7 Patch model
```rust
// project crate: serde, human-editable, stable
#[derive(Serialize, Deserialize, Clone)] #[serde(default)]
pub struct PatchSpec { pub id: PatchId /*project-local; 0 in preset files, reassigned on import*/, pub name: String, pub voices: u8, pub legato: bool, pub glide_ms: f32,
    pub oscs: Vec<OscSpec> /*1..=3, padded to 3 by compile_patch*/, pub noise: NoiseSpec, pub filter: FilterSpec,
    pub amp_env: AdsrSpec, pub filter_env: AdsrSpec, pub lfo: LfoSpec, pub routing: FixedRouting,
    pub pan: f32, pub vel_sens: f32, pub trim_db: f32 }
// engine crate: pub fn compile_patch(&PatchSpec) -> SynthPatch   (engine::synth; maps the enums, pads to 3 oscillators, glide ms -> s, then sanitized())
// There is no sample-rate argument: SynthPatch is rate-independent (the instrument derives coefficients from the device rate),
// so engine::synth::SynthPatch is the CompiledPatch of 2.5. The name SynthPatch is kept.
pub enum Wave { Sine, Triangle, Saw, Square }        pub enum NoiseKind { White, Pink /*M17*/ }
pub enum FilterMode { LowPass, HighPass, BandPass, Notch }
```
- Lists use `Vec`, never fixed arrays: RON writes a fixed-size array as a tuple `( )`, which is awkward to hand-edit, and a `Vec` lets a file give fewer than 3 oscillators. There is no per-patch format version, because the file-level `version` covers it.
- Do not use `deny_unknown_fields`, so presets from newer versions still load partially. Units are in field names (seconds, Hz, dB, cents).
- Live knob tweaks go through `SetParam` with no recompile. Synth parameter indexes live in `project::ids::synth` (from M2: voices, legato, glide, velocity sensitivity, pan, trim, noise, amp envelope, and per-oscillator wave, level, semis, cents and pulse width; from M3: the filter, filter envelope, LFO and fixed routings, where a filter mode or LFO shape is its index). Discrete values are whole numbers (a waveform is its index in `Sine, Triangle, Saw, Square`). Indexes are only ever appended. Structural changes recompile and send `SetPatch(Box<PatchSwap>)`, and the old box returns through the garbage queue.
- **As built (M10), `project::patch_param`.** A table `PATCH_PARAMS` of `PatchParamDesc` rows (id `PatchParamId(u16)` = an `ids::synth` constant, optional oscillator index, `Section` Global/Osc/Filter/Env/Lfo/Mod, name, `ParamUnit`, `min`/`max`/`default` in `ids::synth` units, `ParamScale` Linear/Log/Stepped, explicit `coarse` and `fine` steps) drives the Instrument screen. `PatchSpec::get_param(id)` and `set_param(id, value)` read and write by id; `set_param` stores `PatchParamDesc::clamp(value)` (NaN gives the default, Stepped rounds). `rows_for` hides rows of oscillators a patch lacks. The one unit exception is glide: `PatchSpec` stores `glide_ms` and the row (`ParamUnit::StoredMs`, 0 to 10000) works in milliseconds too, so `get_param`/`set_param` and the `SetPatchParam` inverse are bit-exact for every stored value (a ms to s round trip is not). The ms to s conversion (`PatchParamDesc::engine_value`) happens only where a value goes to the engine as `SetParam` (`app-core` translate; the `synth_param_table.rs` test), which still receives seconds. The Instrument screen shows and parses ms as before. Fields without a `ParamId` (name, oscillator count, noise kind) are not in the table and stay structural (`Edit::SetPatch`). Ranges are literal in `project` (it cannot depend on `engine`); `crates/engine/tests/synth_param_table.rs` walks the table against the engine's defaults and clamps, so a drifting bound fails a test.
- **Preset file** (M4): `(format: "synth-patch", version: 1, patch: (...))`, written by `project::patch::preset_to_ron` (id forced to 0, `depth_limit(3)` so each oscillator is one line, ends with a newline) and read by `preset_from_ron`. Load rules: `format` must equal `"synth-patch"` (a missing one is rejected, so a project file is never taken for a preset); a missing `version` (0) counts as 1; a version above `PATCH_VERSION` is `TooNew`; unknown fields and RON comments are accepted; nothing is clamped on load (`compile_patch` clamps) and nothing panics on bad input.
- Factory presets (`presets/*.ron`, via `include_str!`): Sub Pluck Bass, Saw Lead, Warm Pad. The files are canonical, byte-identical to `preset_to_ron` of the loaded patch (a test pins it). Kick, Snare and Closed/Open Hat arrive with M13.

### 3.8 Parameter smoothing
A one-pole `Smoothed` (5-20 ms) for synth parameters. The mixer uses per-block linear ramps (section 5.2). Smooth in the perceptual domain (octaves for cutoff, linear amplitude for gain). Discrete parameters (waveform, mode) switch immediately.

**As built (M10).** Smoothed (10 ms): oscillator levels, pulse width, cutoff, resonance, pan and trim output gains, velocity gain. Applied immediately, so stepping them on a held note can be audible as a jump: oscillator wave, semitones and cents, filter mode, drive and keytrack, LFO wave, rate, fade and retrigger, all routing amounts, and envelope times (`Adsr::set_params`). M10 promises finite output for these (tested) but not click-free edits; smoothing them is an engine task for a later milestone. Changing `VOICES` releases held notes (engine rule).

### 3.9 Sampler instrument (M19, prepared now)
Wanted, but not immediately. Prepared for now so it drops in without format or engine changes:
- **Engine**: `SamplerInstrument` implements the existing `Instrument` trait and is installed with `SetInstrument`, like `DrumKit`. It reuses the voice pool, ADSR, SVF and LFO code from the synth.
- **Sample data** is immutable: `SampleData { sr: u32, frames: u64, channels: Box<[Box<[f32]>]> }`, decoded on the worker thread to f32 (mono, or the first two channels; mono is centred). Each channel is padded with 2 guard frames at both ends so interpolation never reads out of bounds.
- **Ownership**: `Arc<SampleData>` lives only in the instrument's zone table. **Voices never hold an `Arc`**; they store a zone index and a position. The whole instrument is retired through `Garbage::Instrument`, so the last `Arc` is always dropped on the UI side.
- **Edits**: zone and sample structure edits (add zone, change sample, start/end, loop points) are structural. The UI builds a new `SamplerInstrument` and sends `SetInstrument`, and sounding notes fade out over 2 ms (4.4 row: `sampler zone/sample edit -> SetInstrument`). Continuous parameters (zone gain and tune, ADSR, filter) use `SetParam` with `param = zone:6 | index:10` inside the 16-bit field.
- **Playback**: samples keep their native rate, and voices play at `ratio = sample_sr / device_sr * pitch_ratio`, so a device rate change needs no reload. The position is a `u64` frame plus an `f64` fraction (f32 loses precision after about 6 minutes). Interpolation is cubic Hermite. It does not filter aliasing, so v1 clamps the ratio to 0.25..4 per zone and accepts some aliasing above 2. Pre-filtered copies are a later improvement.
- **Zones**: key range, velocity range, root note, tune, gain, start/end, `loop_range: Option<(u64,u64)>` with a forward loop and a crossfade of at most half the loop length, and a one-shot mode for drums. One-shot voices free themselves at the sample end. Stealing uses the synth's rule with a 2 ms fade. `DrumKit` pads can point at a sample instead of a synth patch.
- **Project format**: `Project.samples: Vec<SampleRef { id, name, path, hash }>`, with paths relative to the project file and an xxh3 hash of the file bytes (a mismatch only warns). A `:collect` command copies used samples into `samples/` next to the project. A missing file loads as silence with a warning and keeps its reference.
- **Decoding**: WAV via `hound` first. FLAC/OGG/MP3 import later through a decoding crate such as `symphonia` (unverified).
- **Limits**: samples load fully into RAM (no disk streaming), which is fine for one-shots and short loops. A per-project RAM cap (default 512 MB) is checked on the worker at import, with a clear error.

---

## 4. Sequencer and project model

### 4.1 Model (`project` crate, UI-owned)
As built in M5 (`project::model`; every struct is `#[serde(default)]`, none uses `deny_unknown_fields`, and fields are declared in the order the file writes them):
```rust
pub const PPQ: i64 = 960;  pub type Tick = i64;
pub struct Project { meta, timing: Timing /*ppq, tempo map, one time signature*/, loop_region: Option<LoopRegion>,
    patches: Vec<PatchSpec>, patterns: Vec<Pattern>, tracks: Vec<Track>, mixer: MixerModel,
    /* samples: Vec<SampleRef> (M19) is added later; adding fields is backward compatible */
    #[serde(skip)] next_id: u32 /*next free saved id*/, #[serde(skip)] next_session_id: u64 /*notes, clips*/ }
pub struct Track { id: TrackId, name, color: u8 /*palette index*/, instrument: InstrumentRef, clips: Vec<Clip>,
    strip: StripModel, armed: bool,  /* automation: Vec<AutomationLane> (M16) later */
    #[serde(skip)] slot: Slot /*mixer+engine slot, assigned on load*/ }
pub enum InstrumentRef { Synth(PatchId) /* DrumKit(KitId) M13, Sampler(SamplerId) M19 are added with those milestones */ }
pub struct Clip { #[serde(skip)] id: ClipId, pattern: PatternId, start: Tick, length: Tick, offset: Tick, muted }
pub struct Pattern { id, name, length: Tick, swing: f32, notes: Vec<Note> /*sorted (start,pitch,length,velocity)*/ }
pub struct Note { #[serde(skip)] id: NoteId, start: Tick, length: Tick, pitch: u8 /*C4=60*/, velocity: u8 }
```
- **Pattern pool plus clips** (FL/Ableton style). Edits to a pattern appear in every clip using it. Duplicating a clip shares its pattern, and cloning a pattern is a plain "new pattern" copy.
- Clips on one track cannot overlap (touching is fine), which both the edit validator and the loader enforce. For layering, use two tracks, which also means two mixer channels.
- **Session ids and equality.** `NoteId(u64)` and `ClipId(u64)` are session-only (not saved) and assigned sequentially from 1 on load. `Slot`, `next_id` and `next_session_id` are not saved either, and loading never trusts them: `next_id` is recomputed as the largest saved id (tracks, patterns, patches, returns) plus 1. `==` on `Note`, `Clip`, `Track` and `Project` is **content equality** that ignores all of these, so `load(save(p)) == p` and undo round trips compare content. Slots are real state in memory; tests check them separately. New things get ids from `Project::alloc_id()` (saved ids, one counter shared by all kinds) and `alloc_session_id()`; an edit carries the ids, so it can be replayed.
- **Orders kept** (by load and by every edit, so an edit and its inverse restore the same order): patches and patterns sorted by id, clips sorted by start, notes sorted by `(start, pitch, length, velocity)` (`Pattern::sort_notes`, `Note::sort_key`, `partition_point` range queries). Tracks are in display order.
- Insert parameters are `BTreeMap<String, f32>`, so saved output is deterministic.
- **Swing is applied at compile time** on a fixed 1/16 grid (`g = PPQ/4`), never stored in notes (rule in 4.2).
- A track references its `Slot` (a stable mixer index, `0..MAX_TRACKS = 64`). Display order is the `Vec` order, so reordering never touches the audio thread. Removing a track frees its slot, and the inverse (`AddTrack`) puts the track back in the same slot. `Project::free_slot()` returns the lowest free one.
- The timing types are in `project::timing`: `frame_of(tick, &[TempoSeg])` and `tick_of(frame, &[TempoSeg])` (the largest tick whose frame is at or before `frame`). A `TempoSeg { tick, start_frame, bpm, sample_rate }` is built by `tempo_segments(points, sr)`, each segment from the previous one's origin, so nothing drifts.

### 4.2 Compiled form
```rust
pub struct Score { tracks: Vec<Option<Arc<TrackScore>>> /*indexed by Slot, len MAX_TRACKS*/, tempo: Vec<TempoSeg>,
                   loop_region: Option<(Tick,Tick)>, song_end: Tick, version: u64 }
pub struct TempoSeg { tick: Tick, start_frame: i64, bpm: f32, sample_rate: u32 }   // start_frame is for this sr
pub struct TrackScore { events: Box<[ScoreEvent]> /*sorted by (tick, pitch)*/ /* automation: M16 */ }
pub struct ScoreEvent { tick: Tick, pitch: u8, velocity: u8, len_ticks: u32 }   // note-on with a length, saturating
```
API (`project::compile`): `compile_track(&Project, &Track) -> TrackScore` (pure), `compile_all(&Project, sr) -> Score`, and `Compiler::compile(&mut self, &Project, &Dirty, sr) -> Score`. The `Compiler` caches one `Arc<TrackScore>` per `TrackId`. It rebuilds a track when it is in `dirty.tracks`, when `dirty.all_tracks` is set, or when it is not cached yet; otherwise the cached `Arc` is reused (so `Arc::ptr_eq` holds for untouched tracks). Cache entries of removed tracks are dropped, and the tempo segments are rebuilt on every call. The compiler **trusts `Dirty`**: `apply` puts every track that uses an edited pattern into `dirty.tracks`, and a property test checks that the incremental result equals `compile_all` after random edit sequences.

Rules, exactly as implemented. For each non-muted clip of a track, with pattern `P` of length `L`:
- `offset' = clip.offset mod L`. The clip plays pattern positions from `offset'`, wrapping every `L`, for `clip.length` ticks. A note at pattern position `s` appears at clip-relative `r = s' - offset' + k*L` for every integer `k >= 0` with `0 <= r < clip.length` (so a swung note that lands past the pattern end is not also played in the first pass; there is no previous pass to overflow from), at absolute tick `clip.start + r`. Notes with `s < 0` or `s >= L` are not played.
- **Swing** is pattern-local and applied before placement: with `g = PPQ/4 = 240` and `i = s.div_euclid(g)`, an odd `i` moves the start by `round(swing * g * 2/3)` ticks (swing 0.5 gives +80, swing 0.15 gives +24). The length is kept, and the swung start is not wrapped back into the pattern.
- A note whose (swung) start lands at or after the clip end is dropped. A note crossing the clip end is truncated to end there (length stays at least 1).
- Events are sorted by `(tick, pitch, velocity, len_ticks)`. A track emits at most `MAX_EVENTS_PER_TRACK` (2^16, 1 MiB; 64 tracks stay within 64 MiB) events, so a hostile file (a 1-tick pattern over a 2^40-tick clip) cannot exhaust memory. `song_end` is the latest clip end over all tracks, muted clips included (0 if none). A pattern edit never needs more than the tracks that use it. A track compiled into slot `>= 64` is ignored.

The compiled score is incremental per track (`Arc<TrackScore>` shared across scores). Compile on the UI thread, and move it to the worker only if profiling demands it. Drag edits rebuild at most every ~16 ms. A sample-rate change (stream rebuild) recompiles with the new rate, which rebuilds `TempoSeg::start_frame`.

### 4.3 Runtime sequencer (in the engine)
- State per track: a read cursor, an `ActiveNotes` fixed array (160 entries) and a pre-sized `Vec<TimedEvent>` (capacity 1024, cleared per block). Overflow drops the event and counts it. Preallocate for 64 tracks.
- `advance(n)` covers the song-frame window `[f0, f0+n)`. An event fires in the window when `frame_of(tick) < f0+n`, at `frame = frame_of(tick) - f0`. This is integer arithmetic, so positions are identical for any block or callback size. A note's off frame is `frame_of(tick + len_ticks)`. Ordering at the same frame is note-offs before note-ons.
- **Loop wrap**: the loop bounds are converted to frames. Split the block at `loop_end` (iteratively, at most 8 wraps per block), release sounding notes at the wrap, set the position counter to `loop_start` and re-seek the cursors with `partition_point`. *As built, the wrap releases each active note with a normal note-off (not `AllNotesOff`), so tails ring through the wrap.*
- **Score swap mid-play**: the position counter is unaffected, cursors are re-derived, and active notes keep their original end. Stop, pause and seek send `AllNotesOff` (a frame-0 `NoteEvent::AllOff`).
- Transport: Stop sends AllNotesOff and lets effect tails run. A second Stop returns to bar 1. **Count-in** uses the negative position counter, so no separate pre-roll state is needed.
- **Metronome**: a 20 ms sine blip (1.5 kHz accent, 1 kHz otherwise) from a tiny dedicated voice, with beats taken from tick multiples of PPQ. It is routed post-master and pre-device, so it is never exported.
- **As built (M6, `engine::sequencer` and `Engine`).**
  - *Sequencer.* `Sequencer` preallocates all 64 slots: cursor, `ActiveNotes` (160 entries) and a `Vec<TimedEvent>` (capacity 1024, cleared per `advance`). `advance(&Score, n)` covers `[position, position + n)` for any `n <= 65535` (tests use 1 to 1024) and returns the number of loop wraps. Per window each track's events are sorted by `(frame, offs before ons, pitch, velocity)` with `sort_unstable_by_key` (no allocation). A note's off frame is at least one frame after its on.
  - *One entry per pitch.* A note-on for an already active pitch replaces that entry's off frame (the synth retriggers the voice) and cancels the earlier off, so the second note sounds its full length. An off and an on at the same frame are both emitted, off first.
  - *No note chasing.* After a seek or wrap, notes that started before the new position do not sound. Cursors are re-derived with `partition_point(frame_of(tick) < position)`; an event exactly at the position has not fired yet, so a score swap never double-triggers. Active notes survive a swap, even if their track left the score, so nothing sticks. When the swap changes the tempo map, `Sequencer::retime` moves the position and every active note's off frame by musical position (a frame inside a tick keeps its fraction but stays strictly after the tick start, so rounding cannot land on an event that already played); no allocation, and an equal map leaves everything untouched.
  - *Loop wrap* (only while playing, loop taken from the current score; ignored if `end_frame <= start_frame`). When a window reaches past `loop_end_frame`, events fire up to it, then a note-off is emitted for every active note of every track at the wrap frame, the position becomes `loop_start_frame`, cursors are re-derived, `LoopWrapped` is pushed, and the rest of the window continues with frame offsets counted from the wrap frame. A window that ends exactly at the loop end wraps at the start of the next one (so the offs land at the same absolute frame for any window size). Playback that starts (by seek or play) at or after the loop end does not wrap. At most 8 wraps per window: beyond that the rest of the window emits nothing and the position wraps arithmetically (`loop_start + offset mod loop_len`).
  - *Admission and overflow.* A note-on is admitted only if the track's event list keeps room for the off of every active note, so an off is never lost. Otherwise the note is dropped whole and counted in `dropped_notes`: that covers more than 160 simultaneous distinct pitches and more than ~1024 events in a window. Nothing allocates.
  - *Engine integration.* Per 64-frame block: retry garbage, drain commands, if playing advance the sequencer by 64, then build the instrument's list: live events first (frame 0, arrival order), then that track's sequencer events in frame order, for every track that has an instrument (M8: one strip and instrument per track; halt and a playing `Seek` release every track). `playhead_ticks = tick_of(position, tempo)` and `playing` are published after each block's advance.
  - *Transport semantics* (applied at frame 0 of the block that drains the command). `Play`: if stopped, starts advancing from the current position and remembers it as `play_start`; no-op if playing. `Pause`: if playing, stops advancing, sends a frame-0 `AllOff` (in order with live events), forgets the active notes, keeps the position and pushes `TransportStopped`. `Stop`: if playing, as `Pause` and then returns to `play_start`; if already stopped, returns to tick 0 ("a second Stop returns to bar 1") and pushes nothing. `Seek(tick)`: the tick is clamped to `±project::validate::MAX_TICK` (2^40) so the frame math cannot overflow, then position = `frame_of(tick)` with the score's tempo (120 bpm at the engine rate if there is no score), also the new `play_start`; if playing, `AllOff` and the active notes are forgotten; cursors are re-derived. Playback continues past `song_end` in silence.
- **Automation** (M16): lanes are per track on the arrangement and use `ParamId` targets. Evaluate once per block and ramp over one block. While the user holds a knob, the engine ignores that lane's value.

### 4.4 Edits and undo
`Project::apply(Edit) -> Result<(inverse Edit, Dirty), EditError>` (`project::edit`). The variants:
- notes: `AddNote { pattern, note }`, `RemoveNote { pattern, id }`, `SetNote { pattern, note }` (replaces the note with that id);
- clips: `AddClip { track, clip }`, `RemoveClip { track, id }`, `SetClip { track, clip }`;
- patterns: `AddPattern { pattern }`, `RemovePattern { id }`, `SetPatternProps { id, name, length, swing }`;
- tracks: `AddTrack { index, track }`, `RemoveTrack { id }`, `MoveTrack { from, to }`, `SetTrackProps { id, name, color, instrument, armed }`, `SetStrip { track, strip }` (the whole strip);
- patches: `AddPatch { patch }`, `RemovePatch { id }`, `SetPatch { patch }` (replaces by id, whole patch, structural), `SetPatchParam { patch, id: PatchParamId, value }` (M10: one knob, clamped by `PatchParamDesc::clamp`; the inverse is `SetPatchParam` with the exact old value; it marks `MixerOp::PatchParam` in `Dirty.mixer_ops`, not `dirty.patches`; its coalesce key is `(1 << 62) | patch << 16 | id`, disjoint from the velocity keys; a coalesced run is a plain `Group`, `History` does not collapse it, so undo replays the steps; `Missing` for an unknown patch, `Invalid` for an unknown id or a missing oscillator; loading clamps every table parameter into its row range (`PatchSpec::clamp_params` in `validate_and_normalize`, in-range values untouched bit for bit), so the clamped inverse is exact for loaded files too);
- `SetTempo { tempo }`, `SetTimeSignature { sig }`, `SetLoop { region }`, `SetMeta { meta }`, `SetMixer { mixer }` (the whole mixer);
- mixer (M8): `SetStripParam { target: StripId, param: TrimDb|FaderDb|Pan, value }`, `SetStripFlag { target, flag: Mute|Solo, value }`, `SetSoloSafe { target, value: Option<bool> }`, `SetOutput { track, output }`, `AddInsert { target, index, insert }`, `RemoveInsert { target, index }`, `MoveInsert { target, from, to }`, `SetInsertParam { target, index, key, value: Option<f32> }`, `SetInsertBypass`, `SetInsertSidechain`, `AddSend { track, index, send }`, `RemoveSend`, `SetSend`, `AddReturn { index, ret }` (the return carries its slot), `RemoveReturn { id }`, `SetReturnName`, `SetPanLaw { law }`, `SetMasterLimiter { limiter }`;
- `Group(Vec<Edit>)`. Automation edits arrive with M16.

**Semantics.**
- Ids of new things (notes, clips, patterns, tracks, patches, slots) are chosen by the caller (`alloc_id`, `alloc_session_id`, `free_slot`) and stored in the edit, so an edit is replayable and its inverse restores the same ids and slot. An id already in use is an error, and the counters move past any id an edit introduces.
- `apply` validates with the load rules: numbers are clamped the same way (so replaying an edit gives the same result), and structure is checked. Errors are `EditError::{Missing, Duplicate, InUse, Invalid}`. Refused: a clip over a missing pattern or overlapping another clip, `RemovePattern` while a clip uses it, `RemovePatch` while a track uses it, `RemoveTrack` while another strip uses it as a sidechain source, `AddTrack` with a taken or out-of-range slot or past 64 tracks, an instrument naming a missing patch, sends and sidechains naming missing returns or tracks, a bad tempo list, time signature or loop. **An edit that fails leaves the project unchanged.** The inverse restores the exact previous value.
- `Group` applies in order. On the first error it applies the inverses of the parts already applied, in reverse, and returns that error. The inverse of a group is the group of the inverses in reverse order, so a recorded take is one undo step.
- **Dirty per variant:** note and pattern-property edits mark the tracks whose clips use that pattern; `AddPattern` and `RemovePattern` mark nothing (no clip can use them); clip edits mark that track; `AddTrack`, `RemoveTrack` mark that track and `track_list`; `MoveTrack` marks `track_list`; `SetTrackProps` marks that track, plus the new patch when the instrument changed; patch edits mark `patches`; `SetTempo` and `SetTimeSignature` mark `all_tracks`; `SetLoop` marks `loop_region`; every mixer edit marks `mixer` and appends `MixerOp`s to `Dirty.mixer_ops`; `SetMeta` marks nothing.

**History** (`project::history`). `History::push(label, forward, inverse, coalesce: Option<u64>, now_ms)`, `undo(&mut Project) -> Option<Result<Dirty, EditError>>`, `redo(..)`, `can_undo`, `can_redo`, `undo_label`, `redo_label`, `clear`. `Project::edit(&mut history, label, edit, coalesce, now_ms)` applies and pushes in one call. Time is passed in (the model has no clock). A push whose key equals the newest step's key and comes at most 500 ms after it is merged into that step (a flat `Group` of the forwards, and of the inverses in reverse), so a drag is one undo step. The limit is 500 steps (the oldest is dropped), and a new push clears redo. Undo applies the inverse and derives the redo edit from the result of `apply`; if the undo fails, the history is left as it was. **Gesture scope (M12b).** `History::begin_gesture(key)`, `end_gesture()`, `rollback_gesture(&mut Project) -> Result<Option<Dirty>, EditError>` and `gesture_open()` make one pointer drag one undo step: while a gesture is open every `push` merges into one step, whatever its key and time (the label is the first push's). Sealing is lazy: the first push under the gesture seals the newest older step (nothing older can merge with it) and sets the redo stack aside, so a press without movement splits no earlier step and clears no redo. `rollback_gesture` undoes the gesture's step without a trace (the step is dropped, not moved to redo, and the set-aside redo stack comes back); it is what cancelling a drag and a drag that ends where it began use. Every push under a gesture is merged with `chain`, which copies, so n updates cost O(n^2) in copied edits; the app applies at most one drag update per frame (`ui.pending_drag`), which keeps n to a few hundred. Gesture keys count from 1 below 2^60, the range no coalesce key uses; `clear` drops an open gesture. **No new `Edit` and no new Edit-to-Command row**: a gesture only merges the pushes of the existing edits. Property tests cover: apply then inverse restores the project (also for groups), failed edits change nothing, `load(save(p)) == p` with exact floats, the incremental compile equals `compile_all` after random edits (so `Dirty` is complete), and random apply/undo/redo sequences against snapshots.

Every `Edit` has an explicit engine translation. Undo applies the inverse `Edit` and runs the same translation, so there is no diff mechanism.

All commands for one edit go inside `BatchBegin`/`BatchEnd`, in the order listed.

**As built (M8).** `MixerOp`s (`project::dirty`) are self-contained: they carry the values, the insert `kind`, the return slot or a model snapshot (`StripSnapshot`, `MixerSnapshot`: strip model, slot, instrument with its resolved patch, `(ReturnId, Slot)` map), taken when the op ran, so a `Group` (or the undo of one) translates the same as its parts. `app-core::translate` turns the ops into commands in order (`ops_to_commands`), then adds `SetPatch` for the tracks of every `dirty.patches` entry (skipping a `SetPatch` only when it equals the last command of an op that set that track's instrument or patch, so a later `SetInstrument` that overwrote it does not suppress the final one), then one `SetRouting` built from the end-state project if any op needed routing (this replaces the per-row `SetRouting` ordering of the older table: the engine applies a batch before the next block, so only the final table matters; an error becomes a status message and nothing is sent), then `SetScore` if the score changed. Strips are addressed by the slot the end state gives the id; a strip a later op of the same group removed is skipped. The Outbox has a **coalescing barrier**: a `SetParam` replaces an older queued or batched `SetParam` with the same id only if no structural command (`InsertEffect`, `RemoveInsert`, `MoveInsert`, `AddStrip`, `RemoveStrip`, `SetInstrument`, `SetRouting`) comes after the older one, because positional ids may then address something else. Since M10 `SetPatch` is a barrier too: it replaces the whole patch, so a knob value merged into a `SetParam` queued before it would be overwritten by the older patch. `SetRouting` is coalesced like `SetScore` (newest unsent wins). **As built (M10 S3).** `MixerOp::PatchParam { patch, id, value }` (stored, clamped value) is the one op that does not carry its targets: `ops_to_commands` resolves the tracks that use the patch from the end-state project, a deliberate departure from the "translation never reads the end-state project" rule above, and now takes `&Dirty` so it can skip the op when the same batch holds `dirty.patches` for that patch (the whole-patch `SetPatch` then carries the value). Otherwise it emits one `SetParam` per track using the patch. A shared patch is edited in place for all its tracks. Tests: `app-core/src/tests/translate.rs` (one test per op kind and the structural groups of the spec), `tests/mirror.rs` (below).

| Edit | Command(s) |
|---|---|
| `AddNote`, `RemoveNote`, `SetNote`, `AddClip`, `RemoveClip`, `SetClip`, `SetPatternProps`, `SetTempo`, `SetTimeSignature`, `SetLoop` | `SetScore` (incremental compile) |
| `AddPattern`, `RemovePattern`, `AddPatch`, `RemovePatch` | none (nothing plays from them until a clip or track uses them) |
| `SetMeta` | none |
| `AddTrack` | `TrackAdded`: `AddStrip` + `SetInstrument` + `SetRouting` + `SetScore` |
| `RemoveTrack` | `TrackRemoved`: `RemoveStrip` + `SetRouting` (once, at the end of the batch) + `SetScore` |
| `MoveTrack` | none (display order only; slots are stable) |
| `SetTrackProps` (name, color, armed) | none |
| `SetTrackProps` (instrument change) | `InstrumentChanged`: `SetPatch` for that track (`SetInstrument` for a `DrumKit` in M13) |
| `SetPatchParam` (`PatchParam`) | `SetParam` (`ParamId::synth(slot, id)`) per track whose instrument is that patch in the end-state project; skipped when the same batch holds a `SetPatch` for it (`dirty.patches`) |
| `SetPatch` | `SetPatch` (always the whole patch) |
| `SetStrip` | `ResyncStrip`: `AddStrip` (+ `SetInstrument` for tracks) rebuilt from the snapshot + `SetRouting` |
| `SetMixer` | `ResyncMixer`: `resync_commands` (every strip rebuilt, every unused track and return slot removed, so no ghost strips) + `SetRouting` + `SettleMixer` |
| `SetStripParam` (`Param` op) | `SetParam` (`ParamId::{track,return}_strip` or master) |
| `AddSend`, `RemoveSend`, `SetSend` (`SendSet`, carries the return slot) | `SetParam` level (`SEND_LEVEL_DB_BASE + slot`, -120 when removed) and, when set, `SEND_PRE_BASE + slot` |
| `SetStripFlag` (`Flag`), `SetSoloSafe` (`SoloSafe`, the effective value), `SetPanLaw` (`PanLaw`) | `SetMute` or `SetSolo`, `SetSoloSafe`, `SetPanLaw` |
| `SetMasterLimiter` (`Limiter`) | two `SetParam`s (`LIMITER_CEILING_DB`, `LIMITER_RELEASE_MS`) |
| `AddReturn`, `RemoveReturn` (`ReturnAdded`, `ReturnRemoved`) | `AddStrip` (return) plus `SetRouting`, `RemoveStrip(Return(slot))` plus `SetRouting` (the return keys live at its slot) |
| `SetOutput`, `SetInsertSidechain` (`Output`, `InsertSidechain`) | `SetRouting` (whole table, recomputed on the UI thread from the end state) |
| insert add, remove, move (`InsertAdded`, `InsertRemoved`, `InsertMoved`) | `InsertEffect`, `RemoveInsert`, `MoveInsert` + `SetRouting` (the key follows its effect) |
| sampler zone/sample edit (M19) | `SetInstrument` |
| insert param, bypass (`InsertParam` with the insert kind, `InsertBypass`) | `SetParam` (`param_index(kind, key)`, the `ParamDesc` default when the key is removed; `insert::BYPASS`) |

**As built (M12).** No new `Edit` and no new `Command`: the mixer UI only builds existing edits, and compound ones are `Group`s, so one undo step reverts them. The groups: new return (`AddReturn`, one edit), delete return (`RemoveSend` for every track that sends to it, then `RemoveReturn`; undo runs `AddReturn` first, so the sends find the return, and the return gets its own slot back, which `ReturnModel` equality ignores, so tests compare `(id, slot)` lists), delete track (`Project::delete_track_edit(id) -> (Edit, usize)` in `project/src/sidechain.rs`: `SetInsertSidechain { sidechain: None }` for every `Project::sidechain_users(id)`, then `RemoveTrack`; the property test and `:deltrack` run this one builder; `:deltrack` says how many keys it cleared, and undo restores track and keys with their taps), key-only output (`SetStripFlag { Solo, false }` when the track is soloed, then `SetOutput { None }`, so a key-only track never keeps a hidden `solo = true`), and, in the stages that follow (S7, S8), the master fader as `SetStripParam { Master, FaderDb }` (undoable, dirty, saved; single range -120..6) and a held fader, pan, trim, send level or editor key coalescing under a new `mixer_key` family of `app-core/src/coalesce.rs`. `SetInsertParam` values are clamped by the UI with `ParamDesc::clamp` (the project does not know the tables), and writing the default (`value: None`) removes the key. `Project::sidechain_users(TrackId) -> Vec<(StripId, usize)>` (`project/src/sidechain.rs`) lists the inserts a track keys: tracks in order, then returns, then the master. New row: `SetReturnName` | none (display only: `Dirty.mixer` is set without a `MixerOp`, so the project is dirty and nothing is sent). Tests: `project/tests/properties_mixer_fx.rs` (`prop_delete_source_with_keys_group_inverse`, `prop_delete_return_with_sends_group_inverse`, `prop_all_kinds_save_load_roundtrip`), `app-core/src/tests/{mirror_mixer_fx,tracks}.rs` (`deltrack_clears_keys_held_by_tracks_returns_and_master_in_one_step`).

**As built (M11).** No new `Edit` variant and no engine change: every operation is an existing `Edit`, and compound ones are `Edit::Group`s, so one undo step reverts them and the translation table above is unchanged (clip and note edits only send `SetScore`; a new track sends the `AddStrip` batch). The groups: split (`SetClip` for the left half plus `AddClip` for the right half, which gets the cut as its `offset`; no note is edited), moving a clip to another track (`RemoveClip` plus `AddClip`), new track (`AddPatch` plus `AddTrack`, the track gets its own copy of the Init patch), new pattern (`AddPattern` plus `AddClip`), paste, move and delete of a note selection. Clone pattern is a single plain `AddPattern` whose notes get fresh session ids (`alloc_session_id`), and `:deltrack` is a single `RemoveTrack`. The coalesce key namespace (`app-core/src/coalesce.rs`, split by the top bits so unrelated families never merge): bit 63 per-note keys (velocity; bit 61 added for a held move, bit 60 for a held length), bit 62 patch parameters, bit 61 alone (with bits 63 and 62 clear) arrangement keys `kind << 56 | id` for clip move, clip resize, loop start and loop end; a test walks ids 0..1000 plus 0, 1 and 2^56-1 for disjointness. Policies: shrinking a pattern keeps its notes (silent past the end, as in M7); a clip longer than its pattern tiles the pattern (the view model masks the preview at the pattern length); a split leaves the notes alone, so a note that spans the split point is cut by the compile (truncated at the left clip's end, and the right half, which starts at the offset, does not play its tail); the status line says how many notes were cut; there is no note chasing, so a seek into the middle of a long note is silent until the next note-on (engine test `seek_into_long_clip_multi_track_is_silent_until_next_note_on`); moving the loop end below the playhead does not wrap until the next seek (`loop_shortened_below_playhead_does_not_wrap_until_seek`); a note starting where an equal pitch is still sounding retriggers it (and `note.longer` and toggling stop at the next note of the same pitch). Slots are runtime-only and equal the track index after a reload, so a bit-identical offline render of a reloaded song is guaranteed only for songs whose slots equal their indices (a song that deleted a middle track and added another differs in mixer summing order, within 1e-5; `compose_with_deltrack_and_reorder_round_trips`). `App::sync_engine` is now a true resync (`resync_commands`, shared by `attach_audio` and `load_project`), so loading a smaller song over a bigger one leaves exactly its strips. `:deltrack` keeps the track's patch in the song (an orphan patch is saved and reloaded).

### 4.5 Live input and recording
- MIDI (`midir`, **unverified**: check the API first): the callback pushes into its own `rtrb` live-note queue, which the engine drains at the next internal block boundary (frame 0). It does not pass through the UI thread.
- Recording: with the transport rolling and a track armed, the engine tracks held notes (fixed `[Option<..>;128]`) and emits `Event::RecordedNote`. The UI quantizes if configured and commits **one `Edit::Group`**, so a take is one undo step. Recorded start = block-start position minus a user-set input-latency compensation. Loop recording overdubs the same pattern.

---

## 5. Mixer and mastering

### 5.1 Topology (fixed, no general graph)
Tracks send to returns (aux) and output to master. Returns output to master and have no sends, so cycles are impossible. Groups/sub-buses are v2: the `Output` enum starts with `Master` and `None` (a key-only track that feeds a sidechain but is not heard, section 5.8), leaving room for `Group(u8)`. Invalid routes are rejected on the UI thread.

```
input -> trim -> [insert 1..8] -> pre-fader sends -> fader*mute_gain -> pan -> post-fader sends -> post meter -> master / return inputs
```

```rust
pub struct Strip { kind: StripKind /*Track|Return|Master*/, input: StereoBuf, inserts: [Option<InsertSlot>; 8],
    gain: Smoothed, trim: Smoothed, pan: Smoothed, mute: bool, solo: bool, solo_safe: bool,
    sends: [SendState; 8], mute_gain: Smoothed, meter: MeterAcc }       // as built: one post-fader meter, no meter_pre
pub struct Mixer { tracks: [Option<Box<Strip>>;64], returns: [Option<Box<Strip>>;8], master: Strip /*inserts only*/,
                   taps: Box<[[StereoBuf; 2]; 64]> /*sidechain taps, pre and post, 64 KB, section 5.8*/,
                   routing: Box<RoutingTable>, any_solo: bool, pan_law: PanLaw, ... }   // the master limiter lives in MasterChain
```
Strips are built on the UI thread and moved in with `AddStrip`. Processing runs tracks, then returns, then master. Tracks add directly into the `returns[*].input` and `master.input` fields, which are disjoint fields of `Mixer`, so there are no borrow problems. Sidechain taps are also a separate field (`sc_taps`), for the same reason (section 5.8).

### 5.2 Details
- Gain-like parameters ramp linearly across each 64-frame block. The model stores dB (floor -90, fader range -120..+6) and converts to linear when a command arrives.
- **Pan law**: set per project (0, -3, -4.5, -6 dB). It is a balance control, so the centre sits at the law's attenuation. Let `t = (pan+1)*pi/4`. `Minus3dB` is constant power: `gl = cos(t)`, `gr = sin(t)` (centre 0.7071). `Minus6dB` is linear: `gl = (1-pan)/2`, `gr = (1+pan)/2` (centre 0.5). `Minus4_5dB` is the geometric mean of those two (centre 0.5946). `Zero` keeps the louder side at 1.0: `gl = min(1, 1-pan)`, `gr = min(1, 1+pan)` (centre 1.0). Hard pan gives (1, 0) and (0, 1) for every law. NaN pan is centre. The default law is `Minus3dB`, so a centred track is 3 dB quieter than its fader.
- **Mute/solo**: solo-in-place. `audible = !mute && !(any_solo && !solo && !solo_safe)`. Returns are `solo_safe` by default. Changes ramp over 5 ms through `mute_gain`. **As built (M8):** `solo_safe` is `Option<bool>` in the model (`None` = false for tracks, true for returns, so old files load unchanged). Solo on a return does not set `any_solo`, and key-only tracks (`Output::None`) never set it (and never sound). A mute wins over a solo. Pre-fader sends obey mute, post-fader sends follow fader, pan and mute.
- **Levels (as built).** Fader and send levels clamp to -120..=+6 dB in the model (lowered from +24 in M8; load clamps older files) and in the engine; at or below -90 dB the gain is exactly 0. Trim clamps to -60..=+24 dB. The engine handler drops a NaN `SetParam` value and clamps infinities, so "clamps" in 5.3 means exactly that; there is no other NaN rule.
- **Limiter.** Lowering the ceiling mid-signal uses a short grace window so the overshoot counter (`rounding_clamps`) is not tripped by the transition itself.
- A silent strip with no active tails can be skipped (optional optimization), but a strip whose `tapped` bit is set must still write its sidechain tap (zeros if silent).

### 5.3 Effects
```rust
pub trait Effect: Send {
    fn prepare(&mut self, sr: f32, max_block: usize);  // allocates, on the UI thread
    fn reset(&mut self);
    fn set_param(&mut self, id: u16, v: f32);          // RT-safe
    fn process(&mut self, buf: &mut StereoBuf, ctx: &ProcessCtx, n: usize);
    fn accepts_sidechain(&self) -> bool { false }
    fn latency(&self) -> usize { 0 }  fn tail_samples(&self) -> usize { 0 }  fn meter(&self) -> Option<f32> { None }
}
pub struct ProcessCtx<'a> {
    pub sidechain: Option<&'a StereoBuf>,   // key signal for this insert, if routed (section 5.8)
    pub bpm: f32, pub playing: bool,        // for tempo-synced effects later
}
```
The trait is **frozen for v1**, and sidechain is part of it from M8 (section 5.8) so no effect needs to change later. Plugin hosting is permanently out of scope. `EffectKind` (in `project`) is an enum, and `engine::create(kind, sr) -> Box<dyn Effect>` is the single constructor. Every effect declares `ParamDesc`s (name, unit, range, scale, step), so **both UIs render generic parameter controls with no per-effect UI code**. Every `ParamDesc` also has a **stable string key** (`threshold_db`, `ratio`). Saved state is `{kind, bypass, params: {key: value}, sidechain}`, with `params` a `BTreeMap<String, f32>` so the order written is deterministic (alphabetical). Files stay readable and survive reordering of parameter indexes. Unknown keys are ignored and missing ones take defaults. Keys are mapped to `u16` indexes on load, on the UI thread, so the audio path never sees strings. Bypass is a ramped crossfade, disabled for effects with latency.

**As built (M8, `engine::effects`).** `ParamDesc { key, name, unit, min, max, default, scale, step }` with static tables `EQ_PARAMS` and `FILTER_PARAMS` (`param_descs(kind)`, `param_index(kind, key)`); `ParamDesc::clamp` is a UI-thread helper (NaN gives the default). `create(kind, sr)` is the only constructor (since M12 an exhaustive match: every kind is real and `Passthrough` is gone). `create_configured(kind, sr, &params)` applies the saved keys (unknown ignored, missing default). The EQ is six stages (HP, four bands, LP) of RBJ biquads run per block; a band at 0 dB and HP at 20 Hz / LP at 20 kHz are skipped, so a default EQ is a bit-exact identity. The Filter is two TPT SVFs. Bypass is a 5 ms crossfade, skipped entirely once complete. All v1 effects report latency 0, so `Engine::latency_frames` is the limiter lookahead only.

Built-ins (shipped in stages, section 9):
1. **EQ** (M8): 4 bands plus HP/LP as RBJ biquads (f64 coefficients and state), and a **Filter** (TPT SVF).
2. **Compressor** (M12): feed-forward, stereo-linked, log-domain, soft knee, attack/release smoothing, makeup, dry/wet mix, GR meter. **Sidechain input** (section 5.8) with a key high-pass filter (`key_hpf_hz`: 0 = off, otherwise 20-500 Hz) and a key-listen switch.
3. **Delay** (M12): stereo, 4 s preallocated buffer, free time, feedback low-pass, smoothed fractional read. Ping-pong and tempo-sync are later.
4. **Reverb** (M12): Freeverb-style (8 combs, 4 allpasses per channel, lengths scaled by `sr/44100`, right channel offset by 23 samples). FDN is a later upgrade.
5. **Drive** (M12): tanh or hard clip, with tone filter and output compensation. Oversampling comes later.
6. **Limiter** (`dsp`, master, brickwall, **M1**): about 3 ms lookahead, sample-peak detection, min-filter plus boxcar smoothing, release smoothing, ceiling default -1 dBFS. **True-peak is v2**. A final NaN guard and clamp to ±1.0 follow it. That clamp protects the device and is not a mastering tool.

**As built (M12, `engine::effects`).** All four effects are built on the `dsp` primitives (`coeff`, `onepole`, `dynamics`, `delay_line`, `comb`, `shaper`); the `Effect` trait is unchanged. `Percent` parameters are a fraction 0..1 (the UI shows x100). `ParamDesc::coarse_step()` is the keyboard step: the explicit `step` if set, else 1/50 of a Linear range, a factor of 0.05 for Log, 1 for Stepped; the fine step is a tenth of it. Keys (`key: min..max, default`):
- **Compressor**: `threshold_db -60..0, -18`, `ratio 1..20, 4`, `attack_ms 0.1..200, 10`, `release_ms 10..2000, 100`, `knee_db 0..24, 6`, `makeup_db 0..24, 0`, `mix 0..1, 1`, `key_hpf_hz 0..500, 0` (exactly 0 = off, bit exact; above 0 it filters, corner clamped up to 10 Hz), `key_listen 0|1, 0` (a saved parameter: the output is the filtered key). The first four keys are those of the golden fixture. Detection is an instantaneous peak of the stereo-linked key level (floor -120 dB); the gain reduction is smoothed in dB with the attack and release constants, makeup and mix glide over 5 ms, and `reset()` zeroes the gain. The key filters do not run while `key_hpf_hz` is 0, so they are reset when it is switched on (no stale state in the detector). A bypassed compressor publishes 0 GR.
- **Delay**: `time_ms 1..4000, 250`, `feedback 0..1, 0.35` (capped internally at 0.98, so 100% in the UI cannot blow up), `damp_hz 200..20000, 8000`, `mix 0..1, 0.3`. The buffer is 4 s per channel, allocated in `prepare` (UI thread). A time change slews the read position at 0.5 samples per sample, so a jump bends the pitch and never clicks. `reset()` is O(1) (a `valid` length, the buffer is not touched), because park and guard call it on the audio thread. Values below `FLUSH` (1e-18) are stored as exact 0, so a feedback tail never reaches subnormals even without `FtzGuard`.
- **Reverb** (Freeverb, 8 combs and 4 allpasses per channel, lengths scaled by `sr/44100`, right channel +23 samples): `size 0..1, 0.5`, `damping 0..1, 0.5`, `width 0..1, 1`, `wet 0..1, 0.33`, `dry 0..1, 1`. The first, second, fourth and fifth keys are those of the PLAN 7.2 example. Input is sanitised, state is flushed, `tail_samples()` is capped (`MAX_TAIL_S`) and covers the decay below 1e-5 of a sustained input too (the repeats are sized with the steady-state comb gain 1/(1-feedback), not just an impulse), and `reset()` clears the lines (about 120 KB, the one effect whose reset touches its buffers). The allpass is a true Schroeder allpass (`w = x + g*d; y = d - g*w`, `g = 0.5`, unit magnitude at every frequency), a deviation from Freeverb's literal source, whose `output = bufout - input` line is not an allpass. After `tail_samples()` silent input frames the lines are cleared and the wet path is skipped until sound returns (a step below -100 dB, `TAIL_LEVEL`, even after a long held note; an exact zero); a size or damping edit that shortens the tail restarts that silence count, so a ringing tail is never cut. Tests: the natural decay with the idle clear disabled is at most `tail_samples()` and `tail_samples()` is at most twice it (`natural_decay_matches_tail_samples_without_the_idle_clear`), `natural_decay_after_sustained_input_is_below_the_tail_level_at_tail_samples` (DC and 20 Hz input for 3 s, then silence, idle clear disabled: the output at `tail_samples()` is below 1e-5), and `shrinking_the_tail_never_cuts_a_ringing_tail`.
- **Drive**: `mode Tanh|HardClip, Tanh`, `drive_db 0..36, 12`, `tone_hz 200..20000, 20000` (19.9 kHz and up bypasses the tone filter bit exactly, its state keeps tracking the input, so switching it on does not step), `output_db -24..12, 0`, `mix 0..1, 1`. Tanh is normalised so full scale maps to 1 for every drive and 0 dB is near linear; HardClip is `clamp(gain * x)`, so `|y| <= 1`. Drive, output and mix are smoothed per sample (5 ms) and a mode change crossfades over 5 ms.
All four report latency 0 (test `all_effects_report_zero_latency_via_create`), so the key stays sample-aligned without delay compensation.

### 5.4 Mastering chain
Master inserts (typically EQ, then compressor), then the master fader, then the limiter, then the safety clamp. Export to 16/24-bit applies TPDF dither in the writer with a pinned seed. 32-bit float export has none. LUFS metering is v2.

### 5.5 Metering
`MeterBank` is an array of `MeterSlot` atomics (peak L/R, RMS L/R, clip count, GR dB, stored as f32 bits) inside `EngineShared`. The audio thread accumulates with plain floats in `MeterAcc` and publishes once per callback:
- **Peaks and GR** use `fetch_max` on the f32 bits. This is valid because they are non-negative floats, whose bit patterns order like integers. The UI reads with `swap(0)`, so the value is the true maximum since the last UI read and no peaks are lost between ~60 fps UI reads.
- RMS uses the latest value, and clip count is a monotonic counter.

**As built (M8, `engine::meter`).** `MeterBank { tracks[64], returns[8], master }` is a field of `EngineShared`. `MeterSlot::take() -> MeterReading { peak_l, peak_r, rms_l, rms_r, clips, gr_db }` swaps the peaks to 0. Every strip and the master accumulate in a `MeterAcc` and publish once per `process` call (a call that completes no 64-frame block publishes nothing); a removed strip publishes one silent reading. `EngineShared::take_master_peak()` stays as a wrapper over the master slot. Strip clips count samples above 1.0 on the strip's post-fader output, the master counts samples at or above 1.0.

**As built (M10).** Peak hold is done: app-core's crate-private `meter_ballistics::MeterBallistics { peak_hold_db, hold_age_ms }` (pure, `step(peak_db, dt_ms)`) holds the master peak for 1.5 s, then lets it fall 20 dB/s, rising instantly. `App::tick` feeds it from `take_master_peak()`, which stays the only master accessor (a second one would starve the first, because `take` swaps the peaks to 0). `AudioView::Running` carries `peak_hold_db`, and the transport meter draws a `|` tick at the held level. The clip latch (`clip_count`), RMS smoothing and per-strip meters, deferred then, are built in M12 (see "As built (M12, app-core)" below).

**As built (M12, engine side).** The master meter's GR is the larger of the limiter's reduction and the largest gain reduction of the master inserts (`Mixer::take_master_insert_gr_db`, merged in `Engine::process` with `note_gr_db`, which is a max), so a master compressor shows on the master strip. A track or return strip publishes the largest GR over its inserts. The UI-side single-reader rule (one `take()` per slot per tick, in `MeterState`), the ballistics constants and the clip baseline rule are written with S7.

**As built (M12, app-core).** `app-core/src/meter_state.rs`: `MeterState` is the single reader of the engine's meter slots (each `take` swaps the peaks to 0, so a second reader would starve the first). `App::poll_meters`, called once per `tick`, takes every live strip (tracks, returns, master, by routing-table index) once and advances that strip's `StripMeter`; a slot without a strip is not read. Per strip: the peak of each channel (`peak_db[2]`) rises instantly and falls 20 dB/s above the -60 dB floor (`METER_FLOOR_DB`), each channel has its own hold tick (`hold[2]`, the 1.5 s hold then 20 dB/s fall of the M10 `MeterBallistics`), RMS is smoothed in the power domain with a 0.3 s time constant (`rms_sq`, shown as `rms_db`), gain reduction rises instantly and falls 20 dB/s (`gr_db`), and the clip latch is set when the engine's `clip_count` differs from the last one and stays until cleared (`clear_clip`, `clear_all_clips`, wired to keys in S8). The first reading of a strip only sets the clip baseline, because the engine's count starts at 0 on a rebuilt engine. The transport meter reads `MeterState::master().loudest()` (louder channel's peak and hold) and is bit-identical to the M10 meter. `MeterState::reset` runs on `attach_audio` (new engine), `load_project` (new song), and per strip when it appears, vanishes or is replaced by another strip: `live_slots` carries each strip's unique id (`TrackId`, `ReturnId`, 0 for the master), so a track deleted and another added between two ticks, which reuses the slot, is told apart and never inherits the old strip's latch, hold or RMS (`a_strip_replaced_between_polls_starts_fresh`). The master fader is an `Edit` (`SetStripParam { Master, FaderDb }`, `app-core/src/fader.rs`): the global `-`/`=`/`+` master keys of S7 (travel -60..+6 dB, one step below the bottom reached the project's -120 "-inf") were retired in S8 (see the M12 bindings below); the master fader is now edited on the Mixer through `App::edit`, so it is undoable, dirty and saved, with the strip's `fader_key` (`mixer_key` family) coalescing a held key into one undo step. The project is the source of truth, so the engine copy is resent by the mixer resync after a device recovery or rebuild (`master_fader_survives_recovery_rebuild`) and the fader works without an engine (`master_fader_works_without_an_engine`). Tests: `app-core/src/tests/mixer_meters.rs` and `audio.rs`.

**The UI owns the ballistics**: peak hold of 1.5 s then a 20 dB/s fall, RMS smoothing of about 300 ms, and a clip latch triggered by a changed `clip_count`. A separate `rtrb` queue of fixed `[f32; 512]` chunks is reserved for future scope and spectrum views.

### 5.6 Gain staging
Internal f32 never clips. Patches are normalized to about -12 dBFS peak for a single note. Faders default to 0 dB. Aim for mixes peaking near -6 dBFS before the limiter, with a -1 dBFS ceiling. Faders above 0 dB show a distinct "over" colour.

### 5.7 Mixer in the project
Each `Track` owns its `StripModel` (trim, fader, pan, mute/solo flags, output, `Vec<InsertModel>`, sends), so a track and its channel live together in the file (section 7.2). `MixerModel { returns, master, pan_law }` holds the rest. Both live in the `Project`, which is the source of truth.
```rust
pub struct StripModel { trim_db: f32, fader_db: f32, pan: f32, mute: bool, solo: bool, solo_safe: Option<bool>,
    output: Output, inserts: Vec<InsertModel>, sends: Vec<SendModel> }
pub enum Output { Master, None /*key-only track, 5.8*/ }        pub enum Tap { PreFader, PostFader }
pub enum PanLaw { Zero, Minus3dB, Minus4_5dB, Minus6dB }
pub struct InsertModel { kind: EffectKind, bypass: bool, params: BTreeMap<String, f32>,
    #[serde(skip_serializing_if = "Option::is_none")] sidechain: Option<SidechainModel> }
pub struct SidechainModel { track: TrackId, tap: Tap }
pub struct SendModel { to: ReturnId, level_db: f32, pre_fader: bool }
pub struct ReturnModel { id: ReturnId, name: String, strip: StripModel /*solo_safe None = true*/,
    #[serde(skip)] slot: Slot /*session-only 0..8, assigned on load in file order; equality ignores it*/ }
pub struct MasterModel { fader_db: f32, inserts: Vec<InsertModel>, limiter: LimiterModel { ceiling_db: f32, release_ms: f32 } }
``` On load, the loader builds `Box<Strip>` and `Box<dyn Effect>` values (create, prepare, apply params), then sends the commands before the stream starts. Edits emit matching commands (table in 4.4).

**Return rules (as built, M8).** A return has no sends and no key-only output, at most 8 returns exist, at most one send per return on a strip, at most 8 inserts per strip, only master and returns/tracks that the kind allows take trim and pan (the master has neither). Violations are load errors and edit errors. `Project::free_return_slot()` finds the slot for an `AddReturn`.

### 5.8 Sidechain (M12)
- **Source**: any track strip. The **pre-fader** tap (default) is after trim and inserts. The **post-fader** tap is after the gain ramp, before `mute_gain` and pan. Returns and master cannot be sources, because they are processed after all tracks. A track cannot key itself.
- **Destination**: any insert with `accepts_sidechain()` on a track, return or master strip. In v1 that is the compressor; a gate or ducker can use the same path later.
- **Mute and solo never affect the key.** They only gate a strip's contribution to its output and sends (`mute_gain`). A muted or non-soloed source still runs its instrument and inserts and still writes its tap, so its destination keeps ducking. Soloing a destination does not require soloing its source.
- **Buffers**: taps live in the `Mixer` (`taps: Box<[[StereoBuf; 2]; 64]>`, 64 KB), not in `Strip`. When processing strip *i*, the engine borrows `&self.sc_taps` for the inserts' `ProcessCtx`, runs the inserts, releases the borrow, then writes `self.sc_taps[i]` if bit *i* of `routing.tapped` is set. The borrows never overlap, and a strip never reads its own tap because a self-key is rejected. A tapped strip that is empty or silent writes zeros.
- **`ProcessCtx::sidechain`** is `None` only when the insert has no key route; the compressor then detects on its own input. With a route it is always `Some`, and a missing or empty source gives a zeroed buffer, which means zero gain reduction (never a fallback to internal detection). Changing the route resets the key filter and detector state.
- **As built (M8).** `RoutingTable` lives in `project::routing` (`build_routing(&Project)` runs on the UI thread and rejects cycles, a missing source and a non-accepting insert kind). It has two tapped masks (pre and post), so a source may feed both taps, and the engine's `taps` field is `[[StereoBuf; 2]; 64]` (64 KB). Built in M8: processing order, cycle rejection, taps, `ProcessCtx.sidechain` (`Compressor` is the only kind with `accepts_sidechain`). Built in M12: the compressor itself with its key high-pass and key listen (section 5.3), tested on the real effect in `engine/tests/mixer_keys_real.rs`. **Route-change reset:** every `InsertSlot` stores the `KeyRoute` last applied to it, so the key moves with the insert. `Mixer::replace_routing` resets a key-taking insert (`accepts_sidechain()`, the compressor) only when its own stored key differs from the new table's entry at its position (float stores only, the Delay reset is O(1), no allocation), so a detector never keeps the state of its old source (`route_change_resets_detector`) while a compressor moved past another insert keeps its gain reduction (`moving_a_keyed_compressor_keeps_its_gain_reduction`, and `moving_a_keyed_compressor_to_another_key_resets_it`). A newly installed strip or insert adopts the current table's key without a reset. Any other effect keeps its state: a structural edit (`RemoveInsert`, `MoveInsert`) shifts inserts under a changed key entry, and a Reverb or Delay moved into that position must keep its tail (`removing_a_keyed_compressor_keeps_the_neighbours_tail`, and the same swap under the allocation guard in `realtime_effects.rs`). `Project::sidechain_users(id)` lists the inserts a track keys. The Mixer UI (S8 to S11) is not part of this stage.
- **`RoutingTable`** is one fixed-size struct (about 1.3 KB, asserted <= 1536 bytes) built on the UI thread: per-strip outputs, the key map indexed by unified strip index (0-63 tracks, 64-71 returns, 72 master) times 8 inserts as `[Option<KeyRoute { src: u8, tap: Tap }>; 73*8]`, the `tapped_pre` and `tapped_post` `u64` masks, and the track processing `order: [u8; 64]`. It ships as `Command::SetRouting(Box<RoutingTable>)` when an edit is committed (not every drag frame; the Outbox keeps only the newest unsent one), and the old table returns through the garbage queue.
- **Processing order**: Kahn's topological sort with the ready set taken in ascending slot order, so the same project always gives the same order. Edges are only track source to track destination. Returns and master always run after all tracks and need no ordering. In debug builds the engine asserts on `SetRouting` that `order` is a permutation of live tracks with every source before its destinations, and each tap carries a block counter that is checked when read.
- **Cycles** (A keys B while B keys A, directly or through a chain, or A keys A) are rejected on the UI thread with a status message. The engine never sees an invalid table.
- **Key-only tracks** (`Output::None`, tracks only): processed and tapped but not summed into any bus. This is the classic "ghost kick" for pumping without an audible kick. Their meter works. They are excluded from `any_solo` (the UI greys out their solo), so soloing one never silences the mix. Their sends still work; pull the sends down if that is unwanted.
- **Timing**: source and destination are in the same 64-frame block. Every v1 insert reports latency 0 (asserted in a test over `engine::create`), so the key is sample-aligned without PDC. If an effect ever reports latency, the UI warns on routes that cross it until PDC (v2).
- **Missing source** (track deleted): the UI removes the key routing in the same `Edit::Group` (`SetInsertSidechain { None }` for every `Project::sidechain_users`, then `RemoveTrack`; `:deltrack` reports how many keys it cleared), and undo restores both. A plain `RemoveTrack` of a key source is still refused (`InUse`).
- **Tests**:
  - A silent key gives zero gain reduction. With attack 1 ms and ratio 10, a key step from silence to -6 dBFS reaches at least 90% of the steady-state gain reduction within 3 ms (a step, not an impulse: an impulse has no steady state; `key_step_reaches_90_percent_of_steady_gr_within_3ms`).
  - A muted source and a non-soloed source still duck. A soloed key-only track leaves the other tracks audible. The post-fader tap follows the fader but not mute.
  - Return and master compressors keyed by a track work.
  - `MoveInsert` and `RemoveInsert` on the destination move or clear the key as specified. `SetRouting` that names a not-yet-added strip gives a silent key and no panic.
  - An unrouted compressor equals the internal-detector result.
  - Output for any two valid processing orders matches within 1e-6 (float summation order differs), and repeated renders of the same table are bit-identical.
  - Cycle and self-key rejection. Delete-and-undo of a source track (`prop_delete_source_with_keys_group_inverse`, `delete_source_track_clears_keys_and_undo_restores`, `mirror_with_real_effects_and_keyed_delete`). The allocation guard covers the `SetRouting` swap and its garbage retire.

---

## 6. TUI design and GUI path

### 6.1 Structure
- `app-core::App` holds the `Project`, `History`, `EngineHandle`, `Outbox`, `UiModel`, worker handle, status line and live-input state. `App::dispatch(Action)` is the single input entry. `App::tick()` polls events, drains garbage, expires gated notes, updates meter ballistics and flushes the `Outbox`. `App::view() -> ViewSnapshot` gives renderers read-only data.
- `Action` is a semantic enum (move, zoom, place note, mute, adjust parameter, undo, transport, note key down/up, and so on). `Mode` is one of Normal, Insert, Visual, Command, Text. `Screen` is one of Arrangement, Pattern, Instrument, Mixer.
- **Geometry stays in model units** (ticks, semitones, dB). Each frontend converts to cells or pixels.
- `Keymap` is data (TOML via serde) with string keys: nested tables per mode, or `"mode.chord" = "action"` entries. A `HashMap<(Mode, KeyChord), _>` is built from it at load, because tuple keys cannot serialize to TOML. The help overlay is generated from it, so it cannot drift.
- **As built (M12b).** `App::dispatch_pointer(Pointer)` is the second input entry beside `dispatch_key`; `Viewport.body` and the geometry structs (`ArrGeom`, `MixerLayout::hit`) give the frontends and the hit-tests the same cells (6.7).
- **As built (M10).** `UiModel` gains `instrument: InstrumentUi { row, entry }` (the tui derived the list scroll offset from the selected row; since M12b S7 it is `InstrumentUi.first`); `entry: Some` means `Mode::Text`, which `App::dispatch_key` hands to `entry_key` like the command line (no `Scope::Entry`, no `[text.*]` table; `Scope::ALL` is unchanged). `ViewSnapshot.instrument: Option<InstrumentView>` is built only on the Instrument screen (rows, selection, entry text, four curves in model units, `shared_by_tracks`, `audition`, `gate_ms`). `Action` has 47 variants (new: `param.next`, `param.prev`, `param.coarse_up`, `param.coarse_down`, `param.fine_up`, `param.fine_down`, `param.default`, `param.enter_value`, `instrument.audition`). `App.gate_ms` (default 300, clamp 20..5000) is set by `:gate N`.
- **As built (M7).** `App` owns the `Project`, `History`, `Compiler`, `Outbox`, optional `EngineHandle`, `UiModel`, the song path and a dirty flag. Frontends call `App::dispatch_key(KeyChord)` (keymap lookup, or command-line editing in `Mode::Command`), `App::tick(now_ms)` once per frame, `App::set_now_ms` before dispatching input for exact times, `App::set_grid_rows` with the number of pitch rows they show (the tui derives it from the terminal size each frame), and draw from `App::view() -> ViewSnapshot`. `Action` had 37 variants (47 since M10) with TOML names (`transport.play_stop`, `step.toggle`, ...) and a description for the help overlay. `KeyChord` is a `Key` plus ctrl/alt (shift is folded into the character for printable keys, and `shift-tab` equals `backtab`); it parses and prints as `j`, `L`, `space`, `ctrl-l`, `shift-tab`. The keymap file (`crates/app-core/src/default_keymap.toml`, embedded with `include_str!`) has one table per `[<mode>.<scope>]` with `chord = "action"` entries: mode is `normal`, `insert`, `visual`, `command` or `text` (only `normal` is bound in M7; command-line editing is handled by `App`), scope is `global`, `arrangement`, `pattern`, `instrument`, `mixer`, `picker` or `help`. TOML reads the tables as nested maps, `Keymap` builds the `HashMap<(Mode, Scope, KeyChord), Action>` from them, and errors name the offending entry. Lookup: an open overlay (picker, help) uses only its own scope, else the current screen's scope, then global. A user keymap file is not loaded yet. The tui renders from the snapshot only (`crates/tui/src/ui/`: transport bar, tabs, step grid, placeholders, overlays), shows "terminal too small" under 100x30, and takes an optional `SONG.song.ron` argument (a load error exits with status 1 before the terminal is set up).

### 6.2 Event loop
A single thread at a fixed ~60 fps (local kitty only, since SSH is not a target; `--fps` lowers it). Input is drained until the frame deadline, then `app.tick()`, then draw. The draw is skipped when idle and nothing is dirty. Live notes are dispatched at input time, so key-to-sound latency does not depend on the frame rate. MIDI bypasses this loop entirely (2.2). There is no async runtime. Install a **panic hook** that restores the terminal, pops the keyboard flags and signals the engine to fade out. With `panic = "abort"` the hook runs before the abort; it also shows the cursor. SIGTERM, SIGHUP and SIGINT set a flag (`signal-hook`) that the loop checks each frame, so a kill takes the normal exit path; `synth` exits 1 with a message when stdin or stdout is not a tty. Never `println!` while the TUI is up. Logging goes to a file from non-audio threads only.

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

**As built (M10).** The status line stays one plain `String` (no styled struct); the mode mapping gains `TEXT`. There is no reverse-video mode indicator. While typed entry is open the prompt (`Cutoff (Hz)> 1500_  enter:set esc:cancel`) is drawn in the status area.

**As built (M11).** The transport line is a play glyph, `BBT` position, time, `BPM` and signature, the loop label, `SNAP <label>`, ` FOLLOW` when on, then `patch: <name>`: `SNAP` shows the snap of the current screen (Pattern: the roll snap; Arrangement: bar, 1/2 bar or beat), `FOLLOW` is dropped first when the line does not fit. The mock's `OCT 4` is not drawn until M14.

### 6.4 Screens
- **Arrangement**: 2 terminal rows per track (collapsible to 1). A header column holds the name, M/S and a mini meter. Default zoom is 120 ticks per column, so one 4/4 bar is 32 columns. Clip edges use eighth-block glyphs for 8x sub-cell resolution. Clip previews are braille mini piano-rolls written straight to the `Buffer`. The playhead is a full-cell column, and page-flip follow mode is toggled with `F`. Only visible clips are drawn (binary search).
- **Pattern / piano roll**: a piano-key column, one row per semitone, grid columns tied to the snap division, and a velocity lane (`▁..█`). Insert mode is tracker-style (key writes a note at the cursor and advances). A step-sequencer mode serves drum patterns, and a minimal version of it is the M7 vertical slice.
- **Instrument**: a generic list driven by `ParamDesc`, in sections (OSC, FILTER, ENV, LFO, FX) with a value bar and unit per row. Braille visualizations (computed on the UI thread, not from the audio) show an ADSR on a log time axis, the filter magnitude response, and a one-cycle waveform preview. `a` auditions a note.
- **Mixer**: 9-column strips with name, M/S, pan slider, fader and meter column, dB readout, insert slots and send levels, then returns and the master section. Meters are vertical with eighth-block glyphs (green below -12 dB, yellow up to -3 dB, red above), a peak-hold mark and a latching clip cell. `0` snaps a fader to 0 dB.
- The minimum terminal size is 100x30. An `--ascii` theme replaces the block glyphs.
- **As built (M10), Instrument.** Sections GLOBAL, OSC, FILTER, ENV, LFO, MOD (the fixed routings); no FX section (decided in M12: inserts live only on the Mixer, so the Instrument screen has none). The left column (46 wide) is the list with `█░` value bars and the selected row in reverse video; the right column stacks three braille views (amp and filter envelope overlaid on one shared log time axis that ends with the longer of the two, so a column is the same time on both, filter magnitude with the cutoff marked, one-cycle naive waveform), computed on the UI thread from `dsp::adsr::shape` and `dsp::svf::magnitude` each frame. The header shows the patch name, `track N (from Pattern)` (the edited track follows the edited pattern, so `{`/`}` change it) (M11: `{`/`}` re-derive `ui.track` as the lowest-slot track with a clip of the new pattern, keeping the current track if it has one, and an explicit `ui.track` from the Arrangement row wins over the derived rule), the audition pitch (`ui.cursor_pitch`) and, for a patch used by several tracks, `shared by N tracks`: a shared patch is edited in place for all its tracks (no unshare in M10). Hz values show about three significant digits (0.010 to 99999 Hz, so the lowest LFO rate and its fine steps differ); ms values show one decimal below 100. The `--ascii` theme is not built (the `█░` bars, braille plots and hold tick have no fallback). Placeholder screens said Arrangement M11 and Mixer M12; M11 replaced the first and M12 the second, so no placeholder text is left.
- **As built (M11), Arrangement.** Two terminal rows per track (not collapsible), a 15-column header (index, name, a coloured bar), a bar ruler with beat ticks when there is room (otherwise bars only), and clips drawn as blocks with eighth-block edges (`▐ ▌`), the pattern name as the label and a braille preview of the notes built from the view model's masks (the tile is repeated over the clip and masked at the pattern length). The playhead is a reverse-video column, the loop span is marked on the ruler. Default zoom is 120 ticks per column (levels 60 to 3840), the arrangement snap is a bar (`ARR_SNAPS` is a list of the enum `ArrSnap`, variants `Bar`, `HalfBar`, `Beat`, whose `ticks(time_signature)` follows the time signature; it is not a tick table). Follow is on at startup and page-flips when the playhead leaves the view (`F`, global, also on the Pattern screen); with it off nothing scrolls. `ui.track` follows `arr.row` while on the Arrangement (on entering the screen the row first jumps to the edited track, so a track chosen elsewhere is kept; then synced after an edit, undo and load), so `2` opens the row's track and `:deltrack` and `:trackname` act on the highlighted row; `i`/`Enter` opens the clip at the cursor (pattern, track and cursor). Status shows the clip under the cursor (pattern, bar, length and the current pattern). The cursor stops at bar 999.
- **As built (M11), Pattern.** The piano roll replaces the M7 step grid: a piano-key column (black and white key styles), one row per semitone, columns tied to the snap (`1/4`, `1/8`, `1/8T`, `1/16` default, `1/16T`, `1/32`, `1/32T`, `1/64`; `,` finer, `.` coarser) and the zoom (`z`/`Z`, 30 to 960 ticks per column), a bar/beat ruler and a velocity lane of 3 rows (`▁..█`, the maximum velocity per column, the selected note marked). The view model is windowed (`RollView` holds only the visible notes, marking those cut at an edge); `Viewport` carries the sizes the frontend reports (`roll_cols`, `roll_rows`, `lane_rows`, `arr_cols`, `arr_tracks`), and `roll_rows` is 18 at 100x30 (the body is 25 rows), not the 15 the plan first estimated. Notes are added at the snap length. `Visual` (`v`) is a rectangular selection of notes (Pattern only; no multi-clip selection in the Arrangement); `Esc`, a screen change, undo and the command line leave it. `cursor_tick` is always a multiple of the snap, except right after the lane jumps to a note that starts off the grid. The lane has its own focus (`lane.focus`, bound to `t`), then `h`/`l` walk the note starts, `k`/`j` change the velocity (clamped to 1..=127), and unbound keys fall back to the Pattern table.
- **As built (M12), Mixer.** The screen is drawn from `MixerView` and its `MixerLayout` (app-core owns the geometry, so the tui does no dB math and M12b can hit-test the same numbers). A strip is 9 columns wide with a 1-column gap (pitch 10); no cell is ever written outside a strip's 9 columns, so names and labels are truncated. Tracks scroll, then the returns, with the master pinned at the right (10 columns reserved for it); a `\u2502` divider stands before the first return and before the master, and the title reads ` Mixer  3-9 of 14 ` with `\u2039`/`\u203a` when strips are scrolled out. Fixed rows per strip: name (9 cells, the strip's colour block, reversed when selected), flags `M S K` (mute, solo, key-only; solo is dark grey when it has no effect: returns are solo-safe and a key-only track's solo is refused), a 5-cell pan slider (`\u25c4\u00b7\u25cf\u00b7\u25ba`, the thumb moves over the cells), a dB row (fader text left, at most 5 cells, and pan text `C`, `L30`, `R100` right, at most 4 cells; the master has no pan; fader at or below -90 reads `-inf`), 4 insert rows (`[CP]<Kick`: `[` + kind label EQ FL CP DL RV DR + `]`, then `<` and up to 4 characters of the key source, or `>` when key listen is on; bypassed slots are dark grey, the selected slot is reversed, empty slots show `\u00b7`, `+n` marks hidden ones), 2 send rows (1 below a body height of 25; a 3-character return name, a 4-character level, a 2-cell bar; a pre-fader send underlines the name), then the meter block. Insert and send rows are windows (`insert_first`, `send_first`) that keep the selection visible. The meter block has two 1-cell meter columns (L, R) in eighth-block glyphs (`\u2581`..`\u2588`) coloured green below -12 dB, yellow below -3 dB and red above; a peak-hold mark (`\u2594`) in the band colour; a clip cell on top (`!`, red and bold while latched); a fader column (`\u2502` track, `\u25c6` cap, `\u2508` tick at 0 dB) and a gain-reduction column (red, filled from the top with the reversed lower-eighth trick). Meter and fader share one scale, -60..+6 dB, and one rounding rule (`fill_eighths` in `mixer_layout.rs`: the fader cap and the 0 dB tick sit on the row of the meter's top lit cell for the same level, checked for every height), so 0 dB is the same row for both; the pan thumb is `pan_thumb` there (rounded symmetrically, with `pan_at_thumb` as its inverse for M12b); the insert editor panel stops above the detail line, which stays whole; the meters go dark (`MeterState::reset`) while the audio is Recovering, Failed or Disabled; undo and redo close the insert editor, which addresses an insert by index; a fader above 0 dB is `LightRed` and bold (Magenta is in the strip name palette). RMS is shown only as a number (`rms -18.5`) in the one detail line under the strips, which also names the cursor strip, its trim, fader, pan, output, gain reduction, the selected send (pre/post) or insert (key source with tap, key listen) and, on the master, the limiter ceiling. Only the 16 named terminal colours are used. Sizes: 100x30 gives 8 strips and 12 meter rows, 120x36 gives 10 and 18 (`viewport` in `tui/src/ui/mixer.rs`: border 2, detail 1, fixed rows 4, inserts 4, sends 2 or 1). The insert editor is a bordered panel on the right, `EDITOR_WIDTH` 46 columns, listing the parameter rows in the Instrument bar style (`param_list`); while it is open the strip window shrinks by the panel width (`strips_with_editor`). Closing the Mixer closes the editor. The Arrangement header shows the track's `M`/`S` flags; the Arrangement mini-meter is deferred to M15. The `--ascii` theme is still not built.

### 6.5 Keybindings (vim-like modal; the keymap is data, so a non-modal scheme can be swapped in)
| Scope | Keys |
|---|---|
| Global | `Space` play/stop, `Enter` play from cursor, `Home` seek to start, `Ctrl-l` loop toggle, `[` `]` loop start/end, `1`-`4` screens, `Tab`/`Shift-Tab` focus, `?` help, `:` command (`:w :q :export out.wav :bpm 128`), `u` / `Ctrl-r` undo/redo, `Ctrl-s` save, `Esc` return to Normal |
| Movement | `hjkl`/arrows, counts (`4l`), `HJKL` page/bar/octave jumps, `gg`/`G`, `+`/`-` horizontal zoom, `Ctrl-+`/`Ctrl--` vertical zoom |
| Arrangement | `n` new clip, `i`/`Enter` open in Pattern, `x` delete, `y`/`p` copy/paste, `S` split at cursor, `>`/`<` move, `+`/`-` resize, `v` select, `m` mute, `s` solo |
| Pattern | `i` Insert (keyboard notes), `x` delete, `v` select, `Q` quantize, `[`/`]` velocity, `Shift-h/l` length, `,`/`.` grid |
| Instrument | `j`/`k` parameter, `h`/`l` coarse, `H`/`L` fine, `Enter` type value, `a` audition, `0` default |
| Mixer | `h`/`l` strip, `j`/`k` fader, `H`/`L` pan, `m`/`s`, `e` edit insert, `Ctrl-a` add insert, `c` clear clip latch (as built: see the M12 bindings below) |

Avoid `Ctrl-i`, `Ctrl-m` and `Ctrl-Shift-*`, which are ambiguous without the kitty protocol.

**As built (M7), the default bindings** (`default_keymap.toml`; the help overlay lists them from the keymap). They depart from the table above where the milestone has no room yet:
- Global: `q` is `quit`, the same as `:q`: with unsaved changes it does not quit and shows "Unsaved changes: :w to save, :q! to quit without saving"; on a clean song it quits. `Ctrl-c` is `quit.force` (the same as `:q!`): it quits at once, also in the picker and help overlays. `1`-`4` screens, `Tab`/`Shift-Tab` next/previous screen, `Space` play/stop (Stop returns to the play start), `Home` seek to the start (bar 1), `Ctrl-l` loop on/off, `?` help, `:` command line, `u` undo, `Ctrl-r` redo. `Ctrl-s`, `Esc`-to-Normal and the loop-end keys wait for later milestones.
- Temporary (retired in M12): `-` and `=`/`+` moved the master fader by 1 dB. The master fader is now edited on the Mixer (see the M12 bindings below); on the Mixer `-`/`=`/`+` are the trim.
- **As built (M10), Instrument** (`[normal.instrument]`): `j`/`k` or down/up move the row (headers are skipped), `l`/`h` or right/left coarse step, `L`/`H` fine step, `0` default, `Enter` opens typed entry (a plain number in the unit shown in the prompt; a choice row takes an index or a name prefix, and typed names may contain punctuation such as `S&H`; `Enter` sets, `Esc` or `Ctrl-c` cancels; bad input leaves the value and shows a status message), `a` audition, `p` patch picker (loads a preset into the edited patch), `{`/`}` previous/next pattern (and so edited track), `K`/`J` audition octave (the Pattern cursor pitch). No global `Esc` binding is added (typed entry handles it) and `c` stays with the Mixer (M12). `Tab` keeps cycling screens; the list is the only focus. A held `l` or `h` is one undo step while repeats arrive within 500 ms.
- Pattern: `h j k l` and the arrows move the cursor, `H`/`L` (or `PageUp`/`PageDown`) one bar, `K`/`J` one octave, `Enter` toggles the step at the cursor (deviation: 6.5 gives `Enter` to play-from-cursor), `x` or `Backspace` deletes the note, `[` `]` velocity down/up by 8 (one undo step per held key), `{` `}` previous/next pattern, `p` opens the patch picker, `P` plays from the cursor (deviation: `Ctrl-Enter` is unreliable without the kitty protocol).
- Picker: `j k` or the arrows, `Enter` choose, `Esc`/`q` cancel. (As built, M12: a list longer than the overlay scrolls so the selected row is always visible; the renderer derives the window from `selected`.) Help: `Esc`/`?`/`q` close.
- Command line (`:`): `q`, `q!`, `w`, `w PATH`, `bpm N`, `gate [MS]` (the instrument audition gate, 20-5000 ms, default 300, the extension per key repeat; a first press lasts at least 700 ms; without an argument it shows the value), `bars N` (1-64: sets the edited pattern's length; clips over it that spanned exactly the old length, and a loop that spanned exactly one of those clips, follow it in the same undo step; notes past a shortened end are kept but silent); `Enter` runs, `Esc` or `Ctrl-c` cancels.
- A new song (`app_core::default_song`) has one track with a 4-bar pattern (64 steps), one clip over it and a loop around the clip.
- Colours (as built): the TUI uses only the 16 named terminal colours and attributes (reverse video, bold), never 256-colour indexes or RGB, so terminal themes stay readable (fixed indexes vanished into dark-blue themes such as Night Owl). The cursor is `[]` in reverse video on an empty cell and `[]` on the note's colour over a note; empty steps are dots on white-key rows and blank on black-key rows.
- **As built (M11), bindings.** Global additions: `Ctrl-s` saves (like `:w`), `Esc` returns to Normal (leaves Visual and the lane focus), `F` toggles follow. The M7 notes above about `Ctrl-s`, `Esc` and the loop-end keys are superseded. **Pattern** (`[normal.pattern]`): `h j k l`/arrows move by the snap and the pitch, `H`/`L` a bar, `K`/`J` an octave, `Enter` toggles a note (deviation kept), `x`/`Backspace` delete, `[`/`]` velocity, `<`/`>` shorter/longer note, `,`/`.` snap, `z`/`Z` zoom, `Shift`+arrows move the note (or the selection), `v` Visual, `y` yank, `Ctrl-p` paste at the cursor (deviation: the plan's `p` stays the patch picker), `t` velocity lane, `{`/`}` pattern, `P` play from the cursor. In Visual (`[visual.pattern]`): `Esc`/`v` leave, `x`/`Backspace` delete, `y` yank, and `Enter`, `Ctrl-p` and `p` are inert; every other chord falls back to `[normal.*]`, so movement, `<` `>`, `[` `]` and shift-arrows then act on the selection. **Arrangement** (`[normal.arrangement]`, wins over `[normal.global]`; `+` and `-` resize clips here, and the global master-fader keys were retired in M12 S8, see the M12 bindings below): `h`/`l` move by the arrangement snap, `H`/`L` a bar, `j`/`k` tracks, `,`/`.` snap, `z`/`Z` zoom, `n` new clip of the current pattern, `N` new pattern and clip (length: the current pattern's bars, else 4), `i`/`Enter` open, `x`/`Backspace` delete, `d` duplicate after the clip, `c` set the clip's pattern to the current one, `S` split at the cursor, `<`/`>` move by a snap, `K`/`J` move to the track above/below (atomic), `+`/`-` resize, `m` clip mute, `T` new track, `[`/`]` loop start/end at the cursor, `g` seek to the cursor, `P` play from the cursor, `{`/`}` choose the pattern `n` places. `Ctrl-l` still toggles the loop (in the Arrangement, with no loop set, it loops the clip under the cursor). Mute/solo keys for tracks arrived in M12 as `M` and `s` (see the M12 bindings below). Deferred: drum step mode (M13), tracker insert and quantize (M14), a clip clipboard, `:timesig` and the mouse. Shift-arrows need a terminal that reports them (a manual checklist item).
- **As built (M11), command line.** In addition to the M7 list: `e [PATH]` and `e! [PATH]` (load a song file over the session; with unsaved changes it refuses without `!`; a missing or corrupt file reports the error and keeps the project), `new` and `new!` (the default song, no file name), `wq` and `x` (save, then quit only if the save worked), `w!` (`w! PATH` overwrites), `track` (a new track with its own Init patch, in the lowest free slot, selected), `deltrack` (the highlighted track on the Arrangement, else the edited track, with its clips; never the last), `newpat [BARS]` (new pattern plus a clip at the arrangement cursor on the edited track), `clone` (copy of the edited pattern with fresh note ids), `name TEXT` (rename the edited pattern), `trackname TEXT` (the same target as `deltrack`). `:w PATH` sets the song path and refuses to overwrite another existing file without `!`; `:w` and `Ctrl-s` without a path say "No file name (use :w PATH)". A load replaces the whole session: history, compiler, selection, cursors and queued commands start over, the engine gets one resync batch (`Stop`, `Seek(0)`, `Panic`, the mixer, the score), the title shows the path and the song is clean.

- **As built (M12b), 6.5.** `:mouse [on|off]` toggles capture; `view.scroll_up`, `view.scroll_down`, `view.scroll_left`, `view.scroll_right` (`Ctrl-y`, `Ctrl-e`, `Alt-h`, `Alt-l`) scroll the view without moving the cursor, as the wheel does (6.7).

### 6.6 Playing notes from the computer keyboard
Two-row piano layout (`a w s e d f t g y h u j k`), `z`/`x` for octave, and a sticky piano mode on `Ctrl-k`. The layout is data, uses produced characters and is layout-aware. The same logic is first prototyped in the M2 `examples/keyboard.rs` (a minimal crossterm raw-mode program with the gate fallback below, and kitty release events when supported).
1. **Kitty keyboard protocol** when `supports_keyboard_enhancement()` is true. Push all three flags (`DISAMBIGUATE_ESCAPE_CODES | REPORT_EVENT_TYPES | REPORT_ALL_KEYS_AS_ESCAPE_CODES`) only while piano mode is active. Press sends NoteOn, Release sends NoteOff, and Repeat is ignored. Real sustain and chords work.
2. **Fallback**: NoteOn on press with a fixed gate (default 300 ms, `:gate`) extended by key repeats. Chords sustain only for the gate. Show a status-bar note.
3. **Step entry** needs no key release and works everywhere. This is the main composition path.
4. **MIDI hardware** is the real answer for expressive playing (M14).

**As built (M10).** Only the fixed-gate path (point 2) exists, on the Instrument screen: `a` sends NoteOn at the cursor pitch for the edited track, and a key repeat while the same `(track, pitch)` sounds extends the gate (to `now + gate_ms`, never shorter) without a second NoteOn, so the envelope is not retriggered. The first gate of this held-key audition is at least `HOLD_BRIDGE_MS` (700 ms), because desktops wait 500-660 ms before the first key repeat: a 300 ms first gate ended the note before it, and the first repeat then restarted it (found in the M11 manual check). So a tap sounds 700 ms and a hold sustains the first note until one gate after the last repeat (the step-grid audition keeps its 200 ms and retriggers). While the sequencer plays, `a` is a no-op with a status message, so sequencer voices are not cut; without an engine it says "no audio". Quit sends `Panic`; starting playback and a device rebuild end auditions at once. So does a command that makes the engine release or drop the track's held notes (a `Voices` change, `SetPatch`, `SetInstrument`): the note-off is sent after that batch and the entry is dropped, so the next `a` sends a fresh NoteOn instead of only extending a gate nobody sounds. Kitty release events, piano mode and MIDI are M14; the audition state is keyed by `(track, pitch)` so a release event can call `audition_off` directly.

tmux and screen can swallow the kitty protocol, so detect it at runtime and degrade.

### 6.7 Mouse (M12b)
**As built (M12b S1).** `app-core::pointer` has the crossterm-free `Pointer { kind: Down|Drag|Up(Button) | Wheel(Wheel), col, row, mods }` and `App::dispatch_pointer`, the single entry beside `dispatch_key`; the tui only translates `crossterm::MouseEvent` (`input::map_mouse`: left and right buttons and the wheel, `Moved` and the middle button give `None`) and owns capture (`EnableMouseCapture`/`DisableMouseCapture`, a panic hook that switches capture off before ratatui's restore, `Drop` that disables it unconditionally). Pointer input is ignored when the terminal is below 100x30 (`Viewport.too_small`), a picker or the help overlay is open, Command or Text mode is active, or `:mouse off`. Drag events only store the newest position (`ui.pending_drag`); `Down`, `Up`, any key and `tick` apply it first, so a burst of drag events is one edit and one compile per frame. A drag is `ui.drag` plus a history gesture (4.4); Esc cancels it (consumed), any other key commits it first, a new press, a resize, `:mouse off` or an overlay cancels it, and cancel and a net no-op roll the gesture back without `App::undo` (no status, redo kept, dirty flag as at the press). A second left press on the same cell within 350 ms is a double click (`ui.last_click`, time from `set_now_ms`). While a drag is open or the view is pinned by a wheel scroll, `revalidate_ui` and the playhead follow leave the view alone. `:mouse [on|off]` (`CommandLine::Mouse`), `--no-mouse` and a startup hint. The Mouse help group is the static `MOUSE_HELP`. Deviations from the text below: hit-testing and geometry live in app-core, not in the renderer (the tui may not own application logic, and the GUI reuses them); undo uses the gesture scope; M12b ships as two PRs.

**As built (M12b S2, geometry and hit-tests).** `Viewport.body` is the screen's block (border included) in absolute cells, reported by the frontend. Per-screen geometry structs live in app-core (`geom.rs` `CellRect`; `geom_arr.rs` `ArrGeom`: header column, ruler row, clip area, `TRACK_ROWS` 2; `mixer_layout.rs` `MixerLayout`, now with `MixerLayout::hit` and `absolute_origin`) and the tui draws from the same structs. The hit-tests are pure functions `(geometry, view, cell) -> Target` (`hit.rs` `Target`, `ClipPart`, `LoopEnd`; `hit_arr.rs`, `hit_mixer.rs`; `loop_marker_cols`). They are not a `HitMap`: there is no mutable draw pass and no frame of lag. Tests find the rendered glyphs in a `TestBackend` buffer (tui `tests_pointer_*`: `arr_hit_roundtrip_100x30_120x36`, `mixer_click_roundtrip_*`) so a drifting renderer fails; app-core's `arr_hit_inverts_the_geometry_*` only checks that `hit_arr` inverts the geometry.
**As built (M12b S3, Mixer).** A press on a strip's name selects it; a fader press and drag sets the level from the pointer row (absolute: `fader_db_at_row` from the cap row at the press and the stored level, so a press on the cap changes nothing and a drag back restores the exact value); a pan press and drag sets the pan from the cell (`PanThumb`; the master has no pan and says so). A drag is one undo step, with the same `Edit` as `j`/`k` and `H`/`L` (no new `Edit` and no new `Command`). The wheel scrolls the strip window.
**As built (M12b S4, Arrangement).** A lane press puts the cursor on the cell (floored to the snap) and selects the track; a header press selects the track; a ruler press seeks like `g` at that tick; a clip body drag moves the clip (start snapped to the grid, track under the pointer), a drag from the clip's last cell resizes it (snapped, at least one snap), and a loop marker drag sets the edge like `[` and `]` at that cell (a click without movement seeks there). Every target is absolute from the press, the pointer and a map frozen at the press (`ArrMap`: nothing scrolls during a drag, no auto-scroll, the pointer is clamped to the clip area). Moves and resizes are clamped to the free space (the neighbour clips on the track), so a fast drag stops where a slow one does; a cross-track target that does not fit keeps the last valid position. The cursor follows the clip as the keys do, and cancelling (Esc, `:mouse off`, a new press) restores the project, the redo stack, the dirty flag and also the cursor, row, track and view as they were at the press (`DragState::cursor_at_press`). Wheel: a plain notch scrolls three rows, an Alt-wheel (or sideways) notch four columns, Ctrl-wheel zooms around the pointer column (Shift is left to the terminal); none of them moves the cursor, and the view stays pinned until the next key (`view_pinned`). The four scroll actions `view.scroll_up/down/left/right` (`Ctrl-y`, `Ctrl-e`, `Alt-h`, `Alt-l`; 6.5) share the wheel's methods, so keys and wheel reach the same state; the Pattern and Instrument wheel arrives with M12b PR B. The keyboard parity table is `tests/gestures.rs` (one row per gesture, checked against real presses and history depth). *Review fixes (PR #16):* a press on a clip floors the cursor to the snap but never before the clip's start (`max(snap_floor(tick), clip.start)`), so a bar-snap click on the second of two adjacent half-bar clips selects that clip, not the first (a deviation from plain `snap_floor(tick)`); a clip drag whose pointer is back at the press column restores the exact original span (move and resize), so a clip made at a finer snap that is dragged away and back is a net no-op and records no step; `History` defers the `HISTORY_LIMIT` eviction of a gesture's first push to `end_gesture`, so a rollback leaves a full undo stack intact.
**As built (M12b S5, Pattern press).** `RollGeom` (`geom_roll.rs`: `KEY_WIDTH` 5, the border, `CHROME_ROWS`, `LANE_ROWS`, the grid and velocity-lane rectangles, `viewport_counts`) is shared by the piano roll draw and `hit_roll` (`RollCell`, `RollNote` with `NotePart`; where notes overlap the hit picks the note the keys' `note_under` would). A left press on a grid cell leaves Visual and the lane focus without scrolling, then puts the cursor there (`snap_floor`, as `h j k l` land); a second press on the same cell within 350 ms adds a note of one snap, as `Enter` does; a press on a note puts the cursor on it; a right press on a note deletes it, as `x`. A press never scrolls: the double-click add and the right-click delete run with the view pinned, and a press on a note cut at the left edge puts the cursor on the first shown column (still on the note) instead of the off-screen start. A move or resize drag whose pointer is back at the press column keeps the exact original span (also off the snap grid), so dragging away and back is a net no-op, as for clips. The key gutter and the velocity lane are inert. The wheel scrolls the pitch window (three rows) and the columns (Alt-wheel, four columns); Ctrl-wheel zooms around the pointer column; the clamps are the keys' (`pitch_top` in `[rows-1, 127]`, `scroll_tick` in the pattern).
**As built (M12b S6, Pattern drags).** A drag on a note moves it, or the whole Visual selection it belongs to, in time and pitch (`RollMap` frozen at the press; the grabbed note's start is `snap_nearest(start0 + raw_dt)`, every selected note shifts by the same ticks and semitones, and a target that would leave the pattern keeps the last valid one); a drag from a note's last cell resizes it (`end` snapped, at least one snap, every selected note changed by the same length and capped by the next note of its pitch or the pattern end, as `<` and `>` act per note; a one-cell note has no resize zone); a drag from an empty cell is a rectangle select in Visual mode (selection only: no history, and Esc cancels it). The cursor follows the notes as it does after the keys' move. Each edit drag is one undo step, a drag that ends where it began leaves no step and keeps Visual and redo, and a nudge by key followed by a drag within 500 ms stays two steps (the gesture seals lazily, so a bare click between two nudges does not split them). A 100-note drag is counted in chained edits (`roll_100_note_drag_chain_count`), never timed. A move target that would stack a note on another of the same pitch keeps the last valid position, as the keys refuse that move (audit B20, `placement_blocked`).
**As built (M12b S7, Instrument).** `InstGeom` (`geom_inst.rs`: `LIST_WIDTH` 46, `LABEL_CHARS`, `VALUE_CHARS`, the 8-cell bar) is shared by the Instrument draw and `hit_inst` (`ParamRow`, `ParamBar`). `InstrumentUi.first` is the list's scroll state (it replaces the offset derived from the selected row): keys that move the row set it with `scroll_offset` (the same value as before), a click leaves it, the wheel and the four `view.scroll_*` actions change it without moving the selection. A click on a parameter row selects it (section headers are inert). A press or drag on the value bar sets the value from the cell (the first cell is the minimum, the last the maximum; choice rows pick an index): a press on the cell that holds the stored value changes nothing and a drag back to it restores the exact value, so a coarse 8-cell bar never nudges a value by grabbing it. A bar drag is one undo step; `h l H L` and typed entry remain the precise ways in, and the value a bar reaches is also reachable by typed entry (`inst_bar_equals_typed_entry_for_reachable_value`).
**As built (M12b PR B, summary).** Tests: `tests/pointer_roll.rs`, `pointer_roll_drag.rs`, `pointer_instrument.rs` and the tui round trips `tests_pointer_roll.rs`, `tests_pointer_inst.rs` (glyph cells found in a `TestBackend` buffer at 100x30 and 120x36). `tests/gestures.rs` has one row per gesture (a `DragKind` or click kind to a `Gesture` by an exhaustive `match`, so a new gesture without a row does not compile) with the key sequence that reaches the same state. Smoke: `smoke_mouse.run_mouse_pattern` and `run_mouse_instrument` (a click, a double click, a drag, `u`, a second `u`, then "Nothing to undo"), beside the S1-S4 cases, all in the default smoke run. **The transport bar and tab clicks were not built** (they are not in the M12b done-when); the GUI (M18) reuses the same geometry and hit-tests through a cell. **Cost of a drag:** each update merges into the gesture's step with `chain`, which copies, so a drag of n updates costs O(n^2) in copied edits; `ui.pending_drag` bounds n to one update per frame, which is a few hundred for a long drag.
- **M12b manual checklist (for the user; M12b is not done until it passes).** In a real terminal at 100x30, per terminal (GNOME Terminal, kitty, tmux with `set -g mouse on`): (1) click, double-click, drag and right-click on the Pattern (cursor, add a note, move and resize it with the grid snap visible, rectangle select, delete), and `u` undoes each drag whole; (2) the same for Arrangement clips (move, also to another track, resize), the ruler (seek) and the loop markers; (3) Mixer fader and pan drags (`u` returns each whole) and a click on a strip name; (4) Instrument: click a row, press and drag a value bar, wheel the list; (5) wheel scrolls, Ctrl-wheel zooms around the pointer and Alt-wheel scrolls sideways (report which of the two the terminal delivers; `Ctrl-y`, `Ctrl-e`, `Alt-h`, `Alt-l` are the keyboard equivalents), and `ScrollLeft`/`ScrollRight` on a touchpad; (6) Esc during a drag restores the project; (7) `:mouse off` gives back text selection (and the wheel then acts as arrow keys in some terminals), `:mouse on` captures again, and `--no-mouse` starts with capture off; (8) after `kill` or a panic the terminal is restored (if not, `reset`). Status: **awaiting the user.**

### 6.8 Path to the GUI (egui)
`gui` implements `eframe::App`. `update()` calls `app.tick()`, translates `egui::Event`s to the same `Action`s (real key-up events remove the gate fallback), and draws from `ViewSnapshot` with `egui::Painter` (rects, polylines, a custom fader). It calls `request_repaint_after(~16 ms)` while playing. The `project`, `engine`, `audio-io`, undo, keymap and live-input code are unchanged, and only drawing and native-input translation are duplicated. Milestone M18 is a spike (arrangement plus mixer) to prove the boundary. The egui API is **unverified**, so check it then.

### 6.9 Terminal application vs GUI application
| | **Terminal UI (ratatui)** | **GUI (egui)** |
|---|---|---|
| Advantages | Fast to build and iterate. Tiny dependencies and a single static binary. Works over SSH (not needed here). Keyboard-centric workflow suits tracker-style composing. Low CPU and GPU use. Looks distinctive. Forces a clean engine/UI split, which pays off later. | Pixel-precise timeline, piano roll and sample-accurate drag editing. Real key-up events, so proper keyboard playing. Rich visuals: waveforms, spectrum, smooth meters, envelope and filter curves. Mouse-first workflow is familiar to DAW users. Easier discoverability. Native file dialogs. |
| Disadvantages | Cell-resolution editing (mitigated with eighth blocks and braille, but a ceiling remains). **Key release is unreliable** without the kitty protocol. Terminal-dependent glyph, colour and mouse quirks. Meters and playhead redraws depend on terminal bandwidth and emulator speed, and terminal latency is typically 5-20 ms. Weak for sample waveforms and spectrum. Chord keys are ambiguous. Not everyone finds it pleasant for long sessions. | Slower to build, with more UI code (custom widgets for faders, knobs and a timeline). GPU, windowing and font dependencies. egui is immediate-mode, so complex layouts need care. Heavier binary and more platform differences (X11 vs Wayland). Idle CPU needs management with repaint throttling. |

Recommendation: TUI first. It validates the engine quickly, and the shared `app-core` makes the GUI an incremental addition rather than a rewrite.

---

## 7. Persistence and export

### 7.1 Files and versioning
- **Project file**: `*.song.ron`, one self-contained text file (section 7.2). It embeds patches and the whole mixer. Samples (M19) are the only external files, and they use paths relative to the project.
- **Versioning**: first deserialize a small `Header { format, version }` struct. serde ignores unknown fields by default, so the rest of the file is skipped. A missing `format` is `WrongFormat`, version 0 counts as 1, and a version newer than the app is `TooNew` (even when `project` has a shape this build cannot read). Then `migrate` maps old versions to the current model through old typed structs kept in `project::legacy::vN` (never delete them; version 1 is current, so `legacy` is empty and `migrate` just reads the file). An M5 test pins the header probe against the real `ron` crate. Loading then clamps numbers, sorts notes, assigns note/clip ids and track slots, recomputes `next_id`, and reports structural problems (below) as `ProjectError::Invalid`.
- **Atomic write**: write a uniquely named `create_new` temp file (`.synth-save-<pid>-<n>.tmp`) in the same directory, copy the target's permissions, `fsync` it, `rename` it over the target, then `fsync` the directory (best effort); a failed save removes the temp file. A symlink at the path is followed (the link stays); a dangling symlink is an error, and so is a project that serializes to more than the 64 MiB load cap (the file is left untouched and the song stays dirty). Load reads only regular files up to 64 MiB. Autosave every 60 s while dirty to `<name>.song.ron.autosave`, with recovery on start (M15). Save runs on the worker for large projects.
- **As built (M11), files in the UI.** `:w PATH` sets the song path and refuses to overwrite another existing file unless `:w! PATH`; `:e`, `:new`, `:wq` and `Ctrl-s` are listed in 6.5. A load replaces the session (history, selection, cursors and queued commands reset; the engine gets one resync batch). Slots are not saved, so after a reload they equal the track indices (4.4).
- **As built (M12), bindings.** **Arrangement** (`[normal.arrangement]`): `M` track mute and `s` track solo on the highlighted row (`SetStripFlag`, status messages name the object: "Track Kick muted" against "Clip muted"); `m` stays the clip mute and `S` the split (deviation from the 6.5 table, which gives `m`/`s` to tracks). The only refusal is solo on a key-only track ("key-only track: solo has no effect"). **Mixer** (`[normal.mixer]`, wins over Global; the keys act on the cursor strip and the focused area, `J`/`K` cycle Level, Inserts, Sends, skipping areas the strip lacks, and after `h`/`l` an area the new strip lacks falls back to Level): `h`/`l` (arrows) strip, `j`/`k` the fader on Level (1 dB, `shift`+arrow 0.1 dB) and the insert or send selection elsewhere, `H`/`L` pan on Level (0.05, `shift`+arrow 0.01) and send level on Sends, `p` centre the pan (toggle pre/post on Sends), `0` fader or send level to 0 dB, `-` `=` `+` trim (a deviation: the master fader keys are retired here), `m` `s` mute and solo, `o` toggle a track's output between Master and key-only, `a` or `Ctrl-a` add (the insert-kind picker on Level and Inserts, the send-target picker on Sends; `a` exists because multiplexers eat `Ctrl-a`, and its area dependence is a deviation), `x`/`Backspace` remove the selected insert or send (on a return strip's Level: delete the return, the same Group as `:delreturn`), `b` bypass, `<` `>` move the insert, `e` open the insert editor, `Enter` typed fader value on Level, open the editor on Inserts, typed send level on Sends, `S` sidechain picker for a compressor (`None`, then `<track> pre` and `<track> post` for every other track), `R` new return (a Reverb, wet 1, dry 0), `c`/`C` clear the clip latch of the strip / of all strips. **MixerEditor** (`[normal.mixer_editor]`, active only while the Mixer is shown with the editor open; then Global): `j`/`k` row, `h`/`l` coarse, `H`/`L` fine, `0` default (removes the key from the song), `Enter` typed entry, `b` bypass, `S` sidechain picker, `e`/`Esc` close. Fader, pan, trim, send level and editor keys are clamped (dB to 0.1, pan to 0.01) and a held key is one undo step; only repeated step keys merge, so an editor `0` reset and a typed value are always their own undo step. Refusals are status messages and change nothing: "no insert selected", "only a compressor takes a key", "no return to send to", "strip has 8 inserts", "8 returns is the limit", "master has no trim/pan", "only tracks have an output", "master cannot be muted" / "master cannot be soloed", "returns are solo-safe", "key-only track: solo has no effect", and "select a track strip" for `:trackname`/`:deltrack` on a return or the master. The Mixer cursor starts at the edited track and `ui.track` follows it while the cursor is on a track, so `2`, `3`, `p`, `:trackname` and `:deltrack` act on the strip shown. Commands: `:return [NAME]`, `:delreturn` (the return under the cursor, else the last; deletes its sends in the same undo step), `:returnname TEXT`, `:panlaw 0|-3|-4.5|-6`; `:deltrack` clears the keys other inserts take from the deleted track and says how many. The limiter's ceiling is only shown (master detail line); editing it and per-strip solo-safe are deferred to M15.
- **M12 manual checklist (for the user; M12 is not done until it passes).** In a real terminal with audio, 100x30: (1) hear the kick duck the bass and see the pump on the bass strip's GR cell; (2) the reverb return sounds on the bass send; (3) the master compressor's GR moves; (4) delay time changes glide with no clicks; (5) the 100x30 terminal looks right (strips, detail line, insert editor open); (6) a key-only kick is silent but still ducks the bass; (7) the fader held with `k` (or `j`) is one undo step (`u` returns it whole). Also check that `h`/`l`, `J`/`K`, `e`, `S`, `R`, `a` and the Arrangement `M`/`s` keys feel right.
- **Not saved**: transport position, undo history, note and clip ids. UI view state (screen, zoom, scroll) is an optional `ui` block.
- **Presets**: `PatchSpec` and `InsertModel`/`StripModel` as RON, the same syntax as inside a project. A single patch is a preset file `(format: "synth-patch", version: 1, patch: (...))` (3.7); `format` is probed so a project file is never taken for a preset. Factory presets are embedded (`presets/*.ron`, M4). User presets live in `~/.config/synth/presets/` (via the `directories` crate, unverified).
- **Keymap and app config** (device, host, buffer size, theme, fps): TOML in `~/.config/synth/`.

### 7.2 Project file format (`*.song.ron`)
RON (Rusty Object Notation) is a text format that looks like Rust struct literals. It maps one-to-one onto the serde-derived model types, so the file is the model:

| RON | Meaning |
|---|---|
| `(name: "Bass", voices: 8)` | a struct (struct names are not written) |
| `[a, b, c]` | a list (`Vec`; the model uses no fixed-size arrays, which RON would write as tuples) |
| `{"ratio": 4.0}` | a map |
| `(4, 4)` | a tuple |
| `Saw`, `Synth(2)` | enum variants, with or without data |
| `Some(x)`, `None` | optional values. Fields that are `None` are not written at all |
| `// ...` | comments (allowed when hand-editing; the app does not preserve them on save) |

**Conventions**
- **Time is in integer ticks at 960 PPQ**, stated in the file as `ppq: 960`. Cheat sheet: 1/16 = 240, 1/8 = 480, quarter = 960, one 4/4 bar = 3840. Integers keep positions exact (triplets are 320) and the app shows bars and beats.
- **Pitch** is a MIDI note number (60 = C4, 36 = C2). **Velocity** is 1-127.
- **Units are in field names**: `_hz`, `_s`, `_ms`, `_db`, `_semis`, `_oct`. Levels without a unit are linear 0.0-1.0. Pan is -1.0 (left) to 1.0 (right).
- **Ids** (`TrackId`, `PatternId`, `PatchId`, return ids) are small integers used for references: a clip names its pattern, a track's `instrument: Synth(id)` names its patch, a send names its return, a sidechain names its source track.
- **Effect parameters are saved by stable name** (`"threshold_db"`), not by index.
- **Everything has defaults** (`#[serde(default)]`). Saved files contain every field, but a hand-written file can leave fields out. Unknown fields are ignored, so an older app can open a newer file (losing the new features).
- **Layout**: mostly one item per line, so the file diffs well in git. Tested with ron 0.12: `to_string_pretty(&v, PrettyConfig::new().depth_limit(5))` puts each note, clip, oscillator and master insert on one line. Tempo points spread over a few lines, a track's inserts and sends collapse onto one long line, and so does a return's whole strip. `None` fields (`loop_region`, an insert's `sidechain`) are not written. `BTreeMap` parameters are written in key order. v1 accepts that, and a small custom writer for those lists can fix it later. `compact_structs` is not used (it collapses the whole file). Saved files write every field in struct declaration order, so they are longer than the hand-written example below. A golden-file test (`crates/project/tests/fixtures/example.saved.song.ron`, rewritten with `SYNTH_UPDATE_GOLDEN=1`) pins the output, and another test parses the example below straight out of this file, so the two cannot drift.
- **Enum spellings**: `Wave = Sine | Triangle | Saw | Square`, `FilterMode = LowPass | HighPass | BandPass | Notch`, `PanLaw = Zero | Minus3dB | Minus4_5dB | Minus6dB`, `Output = Master | None`, `Tap = PreFader | PostFader`, `solo_safe` is optional on a strip (absent = false for tracks, true for returns; written only when set; the example below keeps working and its `Compressor` was a pass-through before M12 and is a real compressor since; the effect keys are listed in 5.3), `InstrumentRef = Synth(id)` (`DrumKit(id)` arrives with M13 and `Sampler(id)` with M19; adding variants keeps old files readable), `EffectKind = Eq | Filter | Compressor | Delay | Reverb | Drive`.
- **Validation on load**: notes are sorted and values are clamped to their ranges (loop region ticks 0..=2^40, velocity 1-127, pitch 0-127, lengths at least 1, swing 0-1, bpm 20-999, strip levels and pan to sane ranges; NaN takes the default). These are reported by name (`ProjectError::Invalid`) instead of silently fixed: duplicate track/pattern/patch/return ids, a clip naming a missing pattern, a track naming a missing patch, a send or sidechain naming a missing return or track, overlapping clips on a track, more than 64 tracks, a tempo list that is empty, does not start at tick 0 or is not strictly increasing (tempo ticks above 2^40 are clamped on load and refused by `SetTempo`), a loop with end <= start, `ppq` other than 960, and a time signature that is not n/d with n in 1..=32 and d a power of two in 1..=32. Note, clip and track-slot ids are assigned on load (sequentially from 1, and in track order). Patches and patterns are sorted by id and clips by start, the orders edits keep (4.1).

**Example**: a 4-bar loop with a kick, a bass ducked by the kick through a sidechain compressor, a lead with a reverb send, and a master chain.
```ron
(
    format: "synth-project",
    version: 1,
    project: (
        meta: (title: "First Loop", author: "", notes: "sidechain test"),
        timing: (
            ppq: 960,
            tempo: [(tick: 0, bpm: 124.0)],
            time_signature: (4, 4),
        ),
        loop_region: Some((start: 0, end: 15360)),   // bars 1-4

        patches: [
            (
                id: 1,
                name: "Saw Lead",
                voices: 8,
                legato: false,
                glide_ms: 0.0,
                oscs: [
                    (wave: Saw,    level: 0.8, semis: 0,   cents: -7.0, pulse_width: 0.5),
                    (wave: Saw,    level: 0.8, semis: 0,   cents: 7.0,  pulse_width: 0.5),
                    (wave: Square, level: 0.0, semis: -12, cents: 0.0,  pulse_width: 0.5),
                ],
                noise: (kind: White, level: 0.0),
                filter: (mode: LowPass, cutoff_hz: 1800.0, resonance: 0.35, keytrack: 0.5, drive: 0.0),
                amp_env: (attack_s: 0.005, decay_s: 0.2, sustain: 0.7, release_s: 0.25),
                filter_env: (attack_s: 0.0, decay_s: 0.35, sustain: 0.2, release_s: 0.3),
                lfo: (wave: Sine, rate_hz: 5.0, retrigger: false, fade_s: 0.3),
                routing: (filter_env_oct: 2.5, lfo_to_pitch_semis: 0.1, lfo_to_cutoff_oct: 0.0,
                          lfo_to_amp: 0.0, lfo_to_pw: 0.0, vel_to_cutoff_oct: 1.0),
                pan: 0.0,
                vel_sens: 0.6,
                trim_db: -3.0,
            ),
            // Hand-written short form: every omitted field takes its default.
            (
                id: 2,
                name: "Sub Pluck Bass",
                voices: 1,
                oscs: [(wave: Square, level: 0.7, pulse_width: 0.3), (wave: Sine, level: 0.6, semis: -12), (level: 0.0)],
                filter: (mode: LowPass, cutoff_hz: 400.0, resonance: 0.2),
                amp_env: (attack_s: 0.002, decay_s: 0.3, sustain: 0.4, release_s: 0.08),
                filter_env: (decay_s: 0.15, sustain: 0.0),
                routing: (filter_env_oct: 3.0),
            ),
            (
                id: 3,
                name: "Sine Kick",
                voices: 1,
                oscs: [(wave: Sine, level: 1.0, semis: -24), (level: 0.0), (level: 0.0)],
                amp_env: (attack_s: 0.001, decay_s: 0.25, sustain: 0.0, release_s: 0.05),
            ),
        ],

        patterns: [
            (id: 1, name: "Kick 4/4", length: 3840, swing: 0.0, notes: [
                (start: 0,    length: 240, pitch: 36, velocity: 110),
                (start: 960,  length: 240, pitch: 36, velocity: 100),
                (start: 1920, length: 240, pitch: 36, velocity: 110),
                (start: 2880, length: 240, pitch: 36, velocity: 100),
            ]),
            (id: 2, name: "Bass A", length: 3840, swing: 0.15, notes: [
                (start: 480,  length: 240, pitch: 33, velocity: 100),   // A1 on the off-beats
                (start: 1680, length: 240, pitch: 33, velocity: 90),   // odd 1/16 cell (index 7): swung by round(0.15*240*2/3) = 24 ticks, so it plays at 1704
                (start: 2400, length: 240, pitch: 36, velocity: 100),
                (start: 3360, length: 240, pitch: 31, velocity: 90),
            ]),
            (id: 3, name: "Lead hook", length: 7680, swing: 0.0, notes: [
                (start: 0,    length: 720,  pitch: 69, velocity: 96),
                (start: 960,  length: 480,  pitch: 72, velocity: 90),
                (start: 1920, length: 1920, pitch: 76, velocity: 100),
                (start: 5760, length: 960,  pitch: 74, velocity: 88),
            ]),
        ],

        tracks: [
            (
                id: 1, name: "Kick", color: 1, instrument: Synth(3),
                clips: [(pattern: 1, start: 0, length: 15360, offset: 0, muted: false)],   // 1-bar pattern looped for 4 bars
                strip: (trim_db: 0.0, fader_db: -2.0, pan: 0.0, mute: false, solo: false, output: Master,
                        inserts: [], sends: []),
            ),
            (
                id: 2, name: "Bass", color: 4, instrument: Synth(2),
                clips: [(pattern: 2, start: 0, length: 15360, offset: 0, muted: false)],
                strip: (fader_db: -4.0, output: Master, inserts: [
                    (kind: Compressor, bypass: false,
                     params: {"threshold_db": -24.0, "ratio": 4.0, "attack_ms": 2.0, "release_ms": 120.0},
                     sidechain: Some((track: 1, tap: PreFader))),   // duck the bass under the kick
                    (kind: Drive, params: {"mode": 1.0, "drive_db": 9.0, "tone_hz": 6000.0, "mix": 0.6}),
                ], sends: []),
            ),
            (
                id: 3, name: "Lead", color: 6, instrument: Synth(1),
                clips: [
                    (pattern: 3, start: 0,    length: 7680, offset: 0, muted: false),
                    (pattern: 3, start: 7680, length: 7680, offset: 0, muted: false),
                ],
                strip: (fader_db: -6.0, pan: 0.15, output: Master,
                        inserts: [
                            (kind: Eq, params: {"hp_hz": 150.0, "b3_hz": 3000.0, "b3_gain_db": 2.0}),
                            (kind: Delay, params: {"time_ms": 375.0, "feedback": 0.4, "damp_hz": 5000.0, "mix": 0.25}),
                        ],
                        sends: [(to: 1, level_db: -10.0, pre_fader: false)]),
            ),
            (
                id: 4, name: "Ghost Kick", color: 2, instrument: Synth(3),   // key-only: silent, feeds the master compressor's key
                clips: [(pattern: 1, start: 0, length: 15360, offset: 0, muted: false)],
                strip: (output: None),
            ),
        ],

        mixer: (
            pan_law: Minus3dB,
            returns: [
                (id: 1, name: "Reverb", strip: (fader_db: 0.0, inserts: [
                    (kind: Reverb, params: {"size": 0.8, "damping": 0.5, "wet": 1.0, "dry": 0.0}),
                ])),
            ],
            master: (
                fader_db: 0.0,
                inserts: [
                    (kind: Eq, params: {"lp_hz": 18000.0}),
                    (kind: Compressor, params: {"threshold_db": -12.0, "ratio": 2.0, "attack_ms": 20.0, "release_ms": 200.0},
                     sidechain: Some((track: 4, tap: PostFader))),
                ],
                limiter: (ceiling_db: -1.0, release_ms: 80.0),
            ),
        ),
    ),
)
```
Since M12 the example uses real effect keys, a Drive on the bass, a Delay on the lead and a key-only track ("Ghost Kick", `output: None`, saved as `output: r#None` because RON writes the raw identifier) that keys the master compressor; it is the golden file's source. Field names in this example are the ones the model types should use. Section 3.7 lists the patch fields. A typical 3-minute song is a few thousand lines (mostly notes), loads in milliseconds, and works fine in git.

### 7.3 Export
- **Offline render** (harness from M1, WAV writer from M6): the worker builds a fresh `Engine` from `Score`, with the metronome and live input disabled, and calls the same `process()` as live playback (which enters the `FtzGuard` itself). It renders blocks of 512 frames until the song end, then keeps going until the master is below -80 dBFS for 0.5 s (max tail 10 s, configurable). It discards the limiter's initial latency samples. Progress is reported through an `Arc<AtomicU32>`. Noise and dither are seeded, so repeated exports on one machine are **bit-identical**.
- **WAV output** (hound, v1): 32-bit float, or 16/24-bit int with TPDF dither. Always `finalize()`, via a drop-safe wrapper. Options: range (song, loop), sample rate, depth, tail length. Stem export is v2.
- **As built (M6)** in `engine::offline`:
  - `render_project(&Project, &RenderOptions, &mut dyn AudioSink, Option<&AtomicU32>) -> Result<RenderStats, RenderError>` (and `render_project_to_wav` for a file). `RenderOptions { sample_rate (48000), range: Song | Loop, max_tail_s (10.0), depth: F32 | I16 | I24 }`. The old `render(&mut Engine, frames, callback_frames)` harness stays for tests.
  - The project is compiled with `compile_all`, the score's loop is removed so the render never wraps, and a fresh `Engine::bare` gets the whole mixer from the shared builder (`engine::build::mixer_commands_from`, `SetRouting`, one batch with the score), the same as live. `slot0_patch` stays public for fallbacks. A sample rate of 0 is refused with `RenderError::BadOptions` before any file is created (`WavSink::new` also rejects it). `SetScore`, an optional `Seek` and `Play` are queued before the first `process` call. Every track sounds in an export; a routing error (impossible for a validated project) is `RenderError::BadOptions("invalid routing")`.
  - `Song` renders ticks 0 to `song_end`. `Loop` seeks to the loop start and renders `loop_end - loop_start` (error `NoLoop` without a loop region). The score is cut at the loop end first: later notes are removed and sounding ones end there, so the tail is the release and not the rest of the song.
  - `process` is called with 512 frames at a time. After the range the render goes on until both channels stay below 1e-4 (-80 dBFS) for 0.5 s, or `max_tail_s` is reached. The first `latency_frames()` frames (the limiter lookahead) are discarded and the render continues that long past the range, so the length is exact. Garbage collection, event polling and sink writes happen between `process` calls (UI side).
  - Progress is the per-mille (0..=1000) of the range part, 1000 when done. `RenderStats { frames, tail_frames, peak, non_finite_samples, limiter_overshoots, dropped_notes }`. A song ending at tick 0 renders only the 0.5 s silent tail.
  - `AudioSink { write(&[f32]) -> io::Result<()>, finish() -> io::Result<()> }`, implemented by `VecSink` (memory) and `WavSink` (hound). `finish()` calls `finalize()`, reports its error and is idempotent; dropping a `WavSink` without it still fixes the header, because hound's `Drop` updates it (the error is lost).
  - Depths: 32-bit float is written as is. 16 and 24-bit use TPDF dither from a per-sink xorshift64* generator with a fixed seed (never `rand`): `dither = (r1 - r2)` LSB with `r1`, `r2` uniform in [0, 1), then round and clamp to the integer range (NaN becomes 0). Repeated exports are byte-identical.
  - Examples: `cargo run --release -p engine --example render -- [SONG] [-o OUT.wav] [--rate N] [--depth f32|16|24] [--range song|loop] [--tail-s S]`, and `cargo run --release -p audio-io --example play -- [SONG] [--loop]` for live playback. The embedded demo song is `songs/demo.song.ron` (`project::demo`).
- **Other formats (v2)**: for now, convert the WAV outside the app (`ffmpeg`, `flac`, `opusenc`). To make adding formats local later, the renderer writes into an `AudioSink` trait (`write(&[f32] interleaved)`, `finish()`) from the start, and WAV is its first implementation. Later options, all running on the worker thread so any library is fine:
  - **FLAC**: a pure-Rust encoder crate (unverified).
  - **Ogg Opus / Vorbis**: `libopus`/`libvorbis` bindings (unverified).
  - **MP3**: LAME bindings (unverified).
  - **Pragmatic shortcut**: pipe the rendered PCM into `ffmpeg` when it is installed, which covers every format with one sink.

---

## 8. Crates and dependencies

| Crate | Purpose | Status |
|---|---|---|
| `cpal` | audio device I/O (`audio-io` only), with the `pipewire` feature. `jack` and `realtime-dbus` features exist in 0.18.2 and are not enabled yet (2.6) | verified, in use |
| `symphonia` | FLAC/OGG/MP3 sample import on the worker (after M19) | unverified |
| `rtrb` | wait-free SPSC queues (commands, live notes, events, garbage) | verified, in use |
| `serde` (derive) 1.0.230 | model serialization | used (M4) |
| `ron` 0.12.3 | project/preset files | used (M4) |
| `hound` | WAV export | 3.5.1, used since M6 |
| `ratatui`, `crossterm` | TUI, input, kitty keyboard flags, mouse | verified |
| `signal-hook` 0.3 | `tui` only: SIGTERM/SIGHUP/SIGINT set an `AtomicBool` via `flag::register` (6) | verified (Context7) |
| `unicode-width` 0.2 | `tui` only: display width of text for layout and clipping (`UnicodeWidthChar`, `UnicodeWidthStr`) | verified (Context7) |
| `toml` | keymap and config files | verified (M7, Context7) |
| `midir` | MIDI input (M14) | **unverified** |
| `eframe`/`egui` | GUI (M18) | **unverified** |
| `arrayvec` | fixed-capacity vectors on the audio path (or hand-roll) | unverified |
| `directories` | config/preset paths | unverified |
| `tracing` + file appender | logging off the audio thread | unverified |
| `proptest` | undo and RON round-trip property tests | unverified |
| `rustfft` (dev) | alias/spectrum tests | unverified |
| `criterion` (dev) | benchmarks | verified (Context7, 0.8): dev-dependency of `engine` only, `default-features = false, features = ["cargo_bench_support"]` |
| `libm` (optional) | `no_std`-friendly math in `dsp` | unverified |

The allocation guard is a ~30-line custom `#[global_allocator]` keyed off a thread-local flag, so no dependency (`assert_no_alloc` is an unverified alternative). Deliberately avoided: tokio, `rand` on the audio path, `arc-swap`/`triple_buffer` on the audio path, a general audio-graph crate, `basedrop` (the garbage queue is hand-rolled, see 2.5).

---

## 9. Milestones

Sizes: S is up to about 1 day, M is 2-4 days, L is about 1-2 weeks. All are estimates. The first audible song workflow (M7) comes early, and the safety, guard and offline-render infrastructure comes before the features that need it.

| # | Milestone | Size | Done when |
|---|---|---|---|
| **M0** | Workspace, system devel packages (2.6), CI (`fmt`, `clippy`, `test`), `panic = "abort"` profile, panic hook and terminal guard skeleton | S | `cargo test` is green in CI and an empty ratatui app starts and quits cleanly |
| **M1** | **Sine beep, safe**: `audio-io` opens the default device and plays a sine. A `Command` over `rtrb` changes note and gain (`Smoothed`). 64-frame carry. `FtzGuard`. **`dsp::Limiter` plus NaN guard and clamp on the master from the start.** Thread-local allocation guard. Offline `Engine::process` harness. | S | You hear a sine at the commanded pitch with no clicks on gain changes. The output is identical for callback sizes 1, 17, 64 and 1021 in the offline test (commands queued before frame 0 or injected at 64-frame boundaries by the harness). The limiter never exceeds its ceiling on a full-scale sweep. The allocation guard is green over the process loop. |
| **M2** | Voice and oscillators: `Osc` (sine, saw/square PolyBLEP, tri, white noise), ADSR (per-stage targets), poly `SynthInstrument` with stealing, mono/legato/glide. `audio-io/examples/keyboard.rs`: a minimal crossterm raw-mode example with the gate fallback (and kitty release when available). | M | You can play poly chords from the keyboard with no clicks. Zero-crossing frequency tests pass. Stealing and legato tests pass. |
| **M3** | Filter and fixed modulation: TPT SVF with modes, keytrack, filter env, velocity routing, 1 LFO with fixed destinations | M | The SVF magnitude test passes (about -3 dB at cutoff). A resonant sweep sounds stable and has no NaN. |
| **M4** | Patch model: `PatchSpec` in `project`, `engine::compile_patch`, RON load/save, factory bass/lead/pad, `SetPatch` with the garbage queue and its full-queue policy | M | Presets load, and swapping a patch live causes no allocation or free on the audio thread (verified by the allocator guard). A forced full garbage queue leaks and counts instead of dropping. |
| **M5** | Project model and timing, no audio: `project` crate types, `frame_of`, `Edit` plus `History`, RON save/load with header probe, `compile` to `Score` | M | Undo round-trip and RON round-trip property tests pass. The header-probe test passes. The 7.2 example parses (the test also asserts `lfo.fade_s == 0.3`, because unknown fields are ignored silently), and a golden test pins the `depth_limit(5)` output. Swing, clip looping and truncation golden tests pass. |
| **M6** | Sequencer core: transport, frame-based scheduling, active notes, `SetScore` and retire queue, loop wrap. WAV render (hound, fixed seed) with a `render` example. A hard-coded song plays and renders. | M | **Event frame positions are identical across block sizes 1/17/64/512/1021.** No stuck notes after a score swap, seek or wrap. The song renders to a WAV. |
| **M7** | **Thin vertical slice**: `tui` + `app-core` skeleton (`Action`, `Keymap`, `Outbox`), transport bar, one-pattern step grid, track patch picker (factory presets), play/stop/loop | M | You can toggle steps in the terminal and hear the loop, with CPU and xrun display live. The sequencer is exercised by ear. |
| **M8** | **Mixer core**: strips (trim, fader, pan law, mute/solo), returns with sends, master chain, `MeterBank` (`fetch_max` peaks), `Effect` trait (with `ProcessCtx` and sidechain slot) and EQ/Filter insert, `RoutingTable` with processing order, the mixer rows of the Edit-to-Command table | L | The solo/mute truth table passes (incl. solo-safe returns). The flat-EQ null test passes. A single-callback peak is observed by a UI-rate reader. *As built: see 2.5 (engine API), 4.4 (translation), 5.1 to 5.8.* |
| **M9** | **Engine hardening**: stream rebuild from `Project` (fresh `Engine`), `stream_error` flag handling, `--host/--device` and buffer selection, CPU-load measurement, `criterion` budget | M | An unplugged device recovers through a rebuild. The callback uses under 25% of its budget with 16 tracks and 4 inserts each (release). *As built: see 2.2, 2.6 and 10. Automated proofs done (`app-core` recovery tests, `smoke-tui.py --unplug`, `cpu_budget`). Hardware unplug and reconnect checked by the user on 2026-12-16. **Done.** |
| **M10** | Full TUI shell and instrument screen: generic `ParamDesc` list, envelope and filter braille views, live audition with the fixed-gate fallback | L | You can edit a patch live in the terminal and hear the change. The meter and CPU display animate. *As built: see 3.4, 3.5, 3.7, 3.8, 4.4, 5.5, 6.1 and 6.3 to 6.6. Automated proofs done: headless edit-then-hear tests in `app-core` (`edit_before_note_changes_output`, `live_edit_while_held_changes_output`, `edit_changes_output_for_every_section`, `live_edit_output_is_finite`, `undo_restores_the_exact_output`), the mirror property test (`tests/mirror_patch_param.rs`), `properties_patch_param.rs`, the engine table test (`synth_param_table.rs`), the allocation-guard and callback-size-invariance variants with a mid-run `SetParam`, `cpu_budget`, the meter tests (`meter_animates_over_ticks`, `cpu_rises_instantly_decays_slowly`, `meter_render_differs_between_levels`, `peak_hold_*`), the TUI buffer tests and `smoke-tui.py` (instrument, too-small, instrument panic, `--unplug`). Manual listening checklist (needs a real audio device; run by the user on 2026-12-21: the live Filter Cutoff edit was heard on a real device; undo, save/reload and meter/CPU movement are also covered by the automated tests above): `cargo run -p tui`; press `3`; select Filter Cutoff; press `a`; while it sounds hold `h` and hear the filter close; undo (`u`) and hear it return; `:w`, restart, reload, confirm the value persists; confirm the meter and CPU readouts move while playing. **Done** (2026-12-21).* |
| **M11** | Pattern editor (piano roll, velocity lane, grid/snap) and arrangement timeline (clips, ruler, zoom/scroll, follow, loop, seek), save/load in the UI | L | You can compose a multi-track 16-bar song entirely in the TUI, save it, reload it and get an identical result. *As built: see 4.4, 6.3 to 6.5 and 7.1 ("As built (M11)"). Automated proofs done: the headless end-to-end test `app-core/src/tests/compose_song.rs` (`compose_16_bar_four_track_song_save_reload_identical`: a key-action-only 4-track 16-bar script, `Ctrl-s` without a name as the one deliberate error, `:w`, `:e` into a fresh `App`, equal projects, equal `(TrackId, Slot)` lists, equal compiled scores, identical re-saved bytes and a bit-identical offline render; `compose_flow_makes_no_invalid_edits`, `compose_script_undoes_to_default_song`, `compose_with_deltrack_and_reorder_round_trips`), the per-topic `app-core` tests (`tests/tracks.rs`, `arrangement.rs`, `arr_clips.rs`, `file_ops.rs`, `overlays.rs`, `piano_roll.rs`, `roll_state.rs`), the mirror tests (`mirror_roll.rs`, `mirror_arr.rs`), the `project` properties and timing tests, the TUI buffer tests and `smoke-tui.py` (arrangement, compose-save-reload, open-in-app, dirty guard, arrangement panic, `--unplug`). Manual check in a real terminal by the user (2026-12-21): saving and reopening work. It found one bug, outside M11's code: holding `a` on the Instrument screen restarted the note, because the 300 ms first gate ended before the desktop's first key repeat (fixed with `HOLD_BRIDGE_MS`, section 6.6). **Done** (2026-12-21).* |
| **M12** | Mixer screen (strips, eighth-block meters with ballistics, inserts and sends UI) and the remaining effects: compressor, delay, reverb, drive. **Sidechain routing** (section 5.8) with key-only tracks | L | You can add a reverb return, a master chain and a kick-ducked bass from the TUI. The reverb decays below -100 dB with no denormals, the compressor static curve matches the formula, and the sidechain tests in 5.8 pass. *Deferred from M11: mute/solo keys in the Arrangement (built as `M`/`s`, see 6.5).* **As built: automated proofs done; the manual checklist is awaiting the user, so the milestone is not marked done.** Built: the four effects and the key high-pass and key listen (5.3, 5.8), the effects CPU gate (10), single-reader meters with ballistics and the clip latch (5.5), the master fader as an Edit, the Mixer screen with strips, inserts, sends, returns, sidechain picker and insert editor (6.4, 6.5), the Arrangement `M`/`s`, and the end-to-end song test (`app-core/src/tests/mixer_song.rs`: a reverb return, a master chain and a kick-ducked bass built with key actions only, saved, reloaded and compared with the project, the engine mirror, the RON bytes and an offline render) (with `only_the_kick_key_makes_the_silent_bass_compressor_work`, which proves the duck comes from the key: the bass is silent, so only the kick can cause gain reduction, and removing the key through the UI drops it to 0) and the smoke cases (`scripts/smoke-tui.py`: `run_mixer`, `run_mixer_panic`, `run_mixer_save_reload`, `run_mixer_unplug`, `run_arrangement_mute_solo`). Deferred: limiter ceiling and release editing and per-strip solo-safe (M15), the Arrangement mini-meter (M15), mouse faders (M12b). |
| **M12b** | **Mouse** (section 6.7): mouse capture with `:mouse off`, click and drag in the piano roll (place the cursor, add or remove notes, move and resize with snap, rectangle select), wheel scroll and Ctrl-wheel zoom, Arrangement clips (select, move, resize), ruler seek and loop markers, Instrument rows and value bars, Mixer faders and pan | M | Every mouse action has a keyboard equivalent and the same undo steps (a drag is one step); a drag snaps to the grid; `:mouse off` restores terminal text selection; smoke-tui covers a click and a drag. *Moved forward from M15 on 2026-12-21, after M12 so the Mixer faders are done in the same pass. Numbered M12b so later milestone numbers stay as they are.* **As built, PR A (M12b-1, stages S1-S4):** capture and `:mouse`, the gesture API in `History`, app-core geometry and hit-tests, Mixer fader, pan and strip select, Arrangement select, clip move and resize, ruler seek and loop markers, the wheel and the four scroll actions, and the smoke cases (`run_mouse_capture`, `run_no_mouse`, `run_mouse_mixer`, `run_mouse_arrangement`). **As built, PR B (M12b-2, stages S5-S8):** the Pattern gestures (click, double click, right click, move, resize, rectangle select, wheel and Ctrl-wheel), the Instrument gestures (row click, value bar, wheel), the smoke cases `run_mouse_pattern` and `run_mouse_instrument`, and the docs (README, 6.7). Not built: the transport bar and tab clicks. **Automated proofs done; the manual checklist (6.7) is awaiting the user, so the milestone is not marked done.** |
| **M13** | Percussion: `pitch_env`, per-osc `level_env`, `fixed_freq_hz`, `DrumKit` with choke groups, `SetInstrument`, kick/snare/hat presets | M | A drum loop plays through the mixer, and swapping a track between synth and drum instrument allocates nothing on the audio thread. *Deferred from M11: the drum step mode of the Pattern screen.* |
| **M14** | Live input and recording: kitty piano mode, MIDI (own live-note queue), recording with count-in and quantize, export polish (tail detection, int depths, dither) | L | Held keys sustain in a kitty-capable terminal. A MIDI take records into a clip as one undo step. A repeated export is bit-identical on the same machine, and CI compares against the golden render with a tolerance (or a per-target hash of 16-bit output with the pinned dither seed). *Deferred from M11: tracker-style Insert in the Pattern screen and quantize (`Q`).* |
| **M15** | Polish: autosave and recovery, help overlay generated from the keymap | M | Killing the app mid-edit recovers the project. Every binding appears in the overlay. *Mouse support moved to M12b.* |
| **M16** | Automation lanes | M | A filter-cutoff lane plays back identically across block sizes. |
| **M17** | Synth depth: unison, 8-slot mod matrix, second LFO and mod envelope, tempo-synced LFO, pink noise | M | Old presets still load. Alias-energy tests pass for unison. |
| **M18** | GUI spike: `gui` crate with egui (arrangement and mixer) reusing `app-core` | M | The same project plays and edits in both frontends with no changes to `engine`, `project` or `app-core`. |
| **M19** | Sampler instrument (section 3.9): WAV import on the worker, zones, loop, one-shot, sample pool in the project, `:collect`, DrumKit pads on samples. Can be moved before M18. | L | A drum kit built from WAV one-shots plays through the mixer, a looped pad sample sustains without clicks, and moving the project folder keeps samples working. |
| v2 | Groups/sub-buses, stem export, FLAC/Opus/MP3 export (section 7.3), sample import beyond WAV, markers, time-signature changes, wavetable/FM, hard sync, 24 dB filter, true-peak limiter, LUFS, PDC, arpeggiator, sustain pedal, audio clips | | |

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
- **Engine-mirror consistency**: a property test (`app-core/src/tests/mirror.rs`) that applies random edits and undos, then asserts the engine's compiled mirror matches the project through the Edit-to-Command table. As built (M8) it feeds a real `Engine::bare` through the Outbox (a test `Recorder` forwards commands and batches to the engine handle), drains it, and compares `Engine::mixer_state()` (strips, returns, master, pan law, routing, instruments), the installed score and every track's patch with a fresh engine built from `mixer_commands(project)`. The strategy covers every mixer edit (also `SetStrip`, `SetMixer`, undo and redo, blocked queues) and groups of two or three, including the structural-order groups of 4.4, and asserts no garbage leaked. A project-level counterpart (`project/tests/properties.rs`) replays `Dirty.mixer_ops` onto a model shadow.
- **Outbox**: tests for in-order retry, `SetParam` coalescing, tail-append of `SetScore`, and that structural commands are never lost under a full queue.
- **Benchmarks and the CPU budget gate** (M9). This departs from the earlier wording ("16 voices, and 64 tracks with 4 inserts each ... under 25% of one core"): 256 sustained voices alone cost about 46% of a core, so the 25% target is only meaningful for a defined load. The **reference load** is 16 tracks, each holding a 4-note chord sustained for the whole run (64 voices), each track with 4 active inserts (Eq, Filter, Eq, Filter with non-identity parameters, since a default Eq is an exact identity), 48 kHz, block 64, master limiter on, release profile. CPU load is callback wall time divided by buffer duration (`frames / sr`). The gate statistic is the minimum over 5 windows (after 500 warm-up blocks, 1000 blocks each) of the per-window median load, which must be under 25% (`SYNTH_CPU_BUDGET`, default 0.25); locally the overall p99 must also be under 60%. The max is printed, not gated. Only `Engine::process` is timed (the UI figure also includes `write_frames`). Tests (`crates/engine/tests/cpu_budget.rs`): `reference_load_under_budget`, `reference_load_under_budget_callback_256` (same work in 256-frame calls), and the normal tests `reference_load_is_not_silent` and `reference_inserts_are_applied`; the 64 tracks x 4 voices x 4 inserts case (`stress_64_tracks_reported`) and the 16 tracks x 16 voices case (`tracks16_voices16_reported`) are reported, not gated. Command: `cargo test -p engine --release --test cpu_budget -- --ignored --nocapture`. CI runs it at `SYNTH_CPU_BUDGET=0.35` without the p99 check, to catch regressions on slower shared runners. Measured on the developer machine (i5-8350U, release): reference load 0.197 (block 64) and 0.186 (callback 256) after the Eq optimisation (sample-major processing, previously 0.344); 64 tracks x 4 inserts 0.81; 16 tracks x 16 voices 0.46. **The effects gate (M12).** `reference_plus_fx_within_budget` measures, in one process, the reference load and the **effects load**: the reference project plus one Reverb return fed by 8 sends, a keyed Compressor on each of 4 tracks, a Delay, a Drive, and a master Eq and Compressor (`reference_plus_fx_project(REFERENCE, 1)`). The load figure is defined as for the reference gate (min over 5 windows of the per-window median of `elapsed / (frames / sr)`, block 64). Two checks: the effects load must be under `DEFAULT_FX_BUDGET` = 0.35 (`SYNTH_FX_CPU_BUDGET`, about 1.25x what the dev machine reads), and the effects load minus the reference load of the same process must be under 0.12 (`DEFAULT_FX_DELTA`, about 2x or more the 0.02 to 0.06 the effects add; a relative figure, so a slow machine barely moves it; scaled by `SYNTH_FX_CPU_BUDGET / 0.35` so a loosened budget loosens it equally). Measured on the dev machine (varies with machine load): reference 0.20 to 0.30, with effects 0.26 to 0.32. CI sets `SYNTH_CPU_BUDGET=0.35` and `SYNTH_FX_CPU_BUDGET=0.49`, the same factor 0.35 / 0.25 = 1.4 applied to 0.35, and runs with `--nocapture` so the loads appear in the log. `stress_8_reverb_returns_reported` (8 reverb returns) is reported, not gated.

`criterion` benches (`crates/engine/benches/engine_load.rs`, group `process_64`, `cargo bench -p engine`; smoke `cargo bench -p engine -- --test`) give trend numbers only: reference 272 us per 64-frame call (budget 333 us), 16x16 voices 626 us, 64 tracks 1.09 ms.
- **TUI**: render widgets into a `ratatui` test `Buffer` and snapshot them. Keymap-to-`Action` tests, including TOML round-trip of the keymap. A smoke test that starts the app against a null audio sink.

---

## 11. Risks and pitfalls

1. **The callback length varies** and the sample rate is device-defined. Never assume either, drain commands only at internal 64-frame boundaries, and recompute all coefficients from the actual rate.
2. **Anything that allocates, locks or frees in the callback.** That includes `Arc` and `Box` drops, `Vec::push` past capacity, and `println!`. Route drops through the garbage queue (with its pending-ring and leak policy) and use the allocator guard in CI. The cpal error callback must stay allocation-free too.
3. **Denormals** in filters, envelope tails, comb and delay feedback. Use FTZ/DAZ per callback (restored on drop, also on the export thread) plus explicit flushing and envelope termination.
4. **NaN poisoning**: clamp cutoff and Q before `tan`, and add a per-voice and per-strip NaN guard that resets state.
5. **Stuck notes** on score swap, seek or loop wrap, solved by engine-owned note-offs. Keep the `Panic` command.
6. **Command queue overflow** during fast knob drags. The `Outbox` coalesces `SetParam` per id and never blocks. Structural and discrete commands are queued and retried in order, never dropped, so no resync protocol is needed.
7. **TUI key-release limits.** kitty is the target, so live playing relies on the kitty protocol. The fixed-gate fallback stays for other terminals and for tmux/screen, which can swallow the protocol.
8. **Clipping and gain staging.** The synth does not clamp, so rely on the master limiter and the final safety clamp (both present from M1), with sane default levels.
9. **PolyBLEP assumptions**: `dt < 0.5` and a pulse width clamp. Aliasing at very high notes with heavy drive remains audible (v2: oversampling).
10. **Stream rebuild** (device unplugged or sample-rate change) builds a fresh `Engine` from `Project`, recompiling patches and re-preparing effects. The old engine is never recovered. Tested in `app-core` with a fake backend (`unplugged_device_recovers_through_a_rebuild`, `restart_command_from_failed_startup`, the backoff, fallback, flapping, watchdog and resume tests in `crates/app-core/src/tests/recovery*.rs`) and end to end by `scripts/smoke-tui.py --unplug` (debug null device).
11. **Linux audio hosts**: PipeWire owns the ALSA `default` device, so use the native PipeWire host or the `pipewire` ALSA device (section 2.6). Expose `--host`. Small buffers may xrun on a loaded desktop, so keep 256 as the default, and use rtkit priority where possible. **M9 status**: `--list-devices`, `--host pipewire` and `--host alsa --device alsa:pipewire` were started with real audio on the developer machine (Fedora, PipeWire, Intel PCH) and quit cleanly with the terminal restored. **Hardware check (user, 2026-12-16)**: unplugging the output device while playing and plugging it back in recovers as designed. Not yet tried: `--host alsa --device <hw id>`, a DAC at 44.1 vs 48 kHz, and `play` exiting 3 with "stream lost". Known risk: `Drop` of the ALSA and PipeWire streams joins without a timeout, so a wedged `snd_pcm_close` after an unplug could freeze the UI (a helper thread was declined: cpal `Stream` is not guaranteed `Send`).
12. **Scope creep.** Mod matrix, unison, automation, MIDI and GUI each add large surface. The milestone order keeps the first song-making slice (M7, then M11) well before them.
13. **Drift between model and engine mirror.** Every `Edit` needs a correct inverse and a row in the Edit-to-Command table, so the property tests are mandatory.
14. **Terminal output hygiene.** The panic hook, no stray prints, and logging to a file. Mouse capture (M12b) disables text selection, so document the toggle.
15. **Fixed capacity limits** (64 tracks, 160 active notes, 8 inserts) are deliberate. Raising them is easy but increases memory (about 1 KB of buffers per strip plus effect state).
16. **Panic in the callback.** Unwinding into ALSA is undefined behaviour, so release and dev binaries use `panic = "abort"` (tests still unwind).

---

## 12. Decisions (answered 2026-12-15)

1. **Platform**: Linux only. Audio goes through PipeWire (section 2.6). No macOS or Windows code paths.
2. **Terminal**: kitty, so live keyboard playing uses the kitty protocol. SSH is not a requirement, so the TUI targets ~60 fps.
3. **Plugins**: never. Everything is built in. **Sidechain compression** is in scope (M12, section 5.8), and the `Effect` trait carries the sidechain input from M8.
4. **Sampler**: wanted later (M19, section 3.9). The project format and `Instrument` model are prepared for it now.
5. **Export formats**: WAV only in v1. Other formats are converted outside the app for now, and the `AudioSink` trait keeps adding them later local (section 7.3).

Everything else uses the defaults in this document (vim-like keymap, -3 dB pan law, stereo everywhere, sample-peak limiter, RON files, single tempo, no overlapping clips, mouse after the first song, `DrumKit` at M13) and can be changed later.
