//! The application: project, undo history, compiler, outbox and UI state
//! (PLAN.md 6.1). Frontends feed it key chords or [`Action`]s, call
//! [`App::tick`] once per frame and draw from [`App::view`].

use std::path::{Path, PathBuf};

use engine::{Command, EngineHandle, TransportCmd};
use project::compile::Compiler;
use project::dirty::Dirty;
use project::history::History;
use project::model::Project;
use project::routing::{MASTER_INDEX, RETURN_BASE, STRIP_COUNT, TRACK_BASE};

use crate::action::{Action, ActionKind};
use crate::audio_supervisor::{Rebuilt, Recovery, RecoveryPolicy, Watchdog};
use crate::autosave::Autosave;
use crate::export::ExportJob;
use crate::key::{Key, KeyChord};
use crate::keymap::{Keymap, Mode, Scope};
use crate::lane_hold::LaneHold;
use crate::meter_state::{LiveSlots, MeterState};
use crate::midi::MidiState;
use crate::outbox::Outbox;
use crate::piano::Piano;
use crate::record::Recording;
use crate::roll_state::{MixerViewport, Viewport};
use crate::song::default_song;
use crate::ui_model::{STATUS_MS, UiModel};
use crate::view::Screen;

/// At or below this fader level the strip is silent (the engine gain is
/// exactly 0) and the transport bar shows `-inf` (PLAN.md 5.2). The project
/// accepts faders down to -120 dB (`project::validate::FADER_MIN_DB`).
pub const FADER_MIN_DB: f32 = dsp::db::SILENCE_DB;
pub const FADER_MAX_DB: f32 = project::validate::FADER_MAX_DB;

/// The lowest level a peak meter shows (PLAN.md 5.5: the UI owns ballistics).
pub(crate) const METER_FLOOR_DB: f32 = -60.0;

/// How long a step auditioned while stopped sounds.
pub(crate) const AUDITION_MS: u64 = 200;
/// The instrument audition's gate unless `:gate` sets it, in ms.
pub(crate) const DEFAULT_GATE_MS: u32 = 300;
/// Bounds of `:gate`, in ms (like the keyboard example).
pub(crate) const GATE_RANGE_MS: std::ops::RangeInclusive<u32> = 20..=5000;
/// The shortest first gate of a held-key audition, in ms. Without release
/// events a held key is only seen through its repeats, and desktops wait
/// 500-660 ms before the first one (GNOME/Cinnamon 500, KDE 600, X11 660).
/// A shorter first gate would end the note before the first repeat, which
/// then starts a new note instead of extending the first.
pub(crate) const HOLD_BRIDGE_MS: u32 = 700;

#[derive(Debug)]
pub(crate) struct Audio {
    pub handle: EngineHandle,
    pub device: String,
    pub cpu: f32,
    /// Xruns of the streams this one replaced (the shown total is cumulative).
    pub xruns_base: u32,
    pub watchdog: Watchdog,
    /// Set when a rebuild opened this stream.
    pub rebuilt: Option<Rebuilt>,
    /// The newest `Seek` sent to this stream, until the engine has surely
    /// applied it (see `Audio::resume_point`).
    pub pending_seek: Option<PendingSeek>,
}

/// A `Seek` sent to the engine and the frames it had rendered at that moment.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PendingSeek {
    pub tick: project::timing::Tick,
    pub frames: u64,
}

impl Audio {
    fn new(handle: EngineHandle, device: String, now_ms: u64) -> Self {
        Self {
            handle,
            device,
            cpu: 0.0,
            xruns_base: 0,
            watchdog: Watchdog::new(now_ms),
            rebuilt: None,
            pending_seek: None,
        }
    }
}

#[derive(Debug, Default)]
pub(crate) enum AudioState {
    #[default]
    Disabled,
    Failed(String),
    Running(Box<Audio>),
    /// The stream was lost; the supervisor is reopening it.
    Recovering(Box<Recovery>),
}

/// A note sounding for a step toggled on while stopped.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Audition {
    pub pitch: u8,
    pub track: u8,
    pub off_at_ms: u64,
    /// Started or taken over by a held key (`a`), so key repeats extend it;
    /// a step toggle's preview is not held.
    pub held: bool,
    /// Played with the keyboard in piano mode: starting playback keeps it.
    pub live: bool,
}

/// One note to sound briefly while the transport is stopped.
#[derive(Debug, Clone, Copy)]
pub(crate) struct AuditionReq {
    pub pitch: u8,
    pub vel: u8,
    pub gate_ms: u32,
    /// Send a new `NoteOn` even if the note already sounds (a step toggle);
    /// otherwise a repeat only extends the gate (a held key).
    pub retrigger: bool,
    /// Played with the keyboard in piano mode, also during playback.
    pub live: bool,
}

/// Application state.
#[derive(Debug)]
pub struct App {
    pub(crate) project: Project,
    pub(crate) history: History,
    pub(crate) compiler: Compiler,
    pub(crate) outbox: Outbox,
    pub(crate) keymap: Keymap,
    pub(crate) audio: AudioState,
    /// Strip meters after ballistics; only `poll_meters` reads the engine.
    pub(crate) meters: MeterState,
    pub(crate) ui: UiModel,
    pub(crate) song_path: Option<PathBuf>,
    /// Changed since load or save.
    pub(crate) dirty: bool,
    /// Counts the changes of the project, for autosave.
    pub(crate) revision: u64,
    /// `None`: autosave is off.
    pub(crate) autosave: Option<Box<Autosave>>,
    pub(crate) should_quit: bool,
    /// The latest monotonic time seen, in ms (from `tick` or `set_now_ms`;
    /// the model has no clock). Used for input times and expiry.
    pub(crate) now_ms: u64,
    /// The time of the last `tick`: meter ballistics measure from it, so key
    /// presses (which move `now_ms`) do not shorten the elapsed time.
    pub(crate) last_tick_ms: u64,
    pub(crate) loops_wrapped: u32,
    /// What the app last told the engine (only `App` sends transport commands).
    pub(crate) playing: bool,
    pub(crate) auditions: Vec<Audition>,
    pub(crate) piano: Piano,
    pub(crate) midi: MidiState,
    pub(crate) rec: Recording,
    /// The knobs turned under an automation lane.
    pub(crate) lane_hold: LaneHold,
    pub(crate) export: Option<ExportJob>,
    /// How long `a` on the Instrument screen sounds, in ms.
    pub(crate) gate_ms: u32,
    pub(crate) policy: RecoveryPolicy,
    /// `:audio-restart` was asked for; the next `supervise_audio` runs it.
    pub(crate) restart_requested: bool,
    /// Test hook: stands in for a running engine and records what is sent.
    #[cfg(test)]
    pub(crate) recorder: Option<crate::outbox::Recorder>,
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

impl App {
    /// A new default song without audio (see [`default_song`]).
    #[must_use]
    pub fn new() -> Self {
        Self::new_song()
    }

    /// The default song ("Untitled") without audio.
    #[must_use]
    pub fn new_song() -> Self {
        Self::with_project(default_song(), None)
    }

    /// An existing project (for example one loaded from `path`) without audio.
    #[must_use]
    pub fn with_project(project: Project, path: Option<PathBuf>) -> Self {
        let mut app = Self {
            project,
            history: History::new(),
            compiler: Compiler::new(),
            outbox: Outbox::new(),
            keymap: Keymap::default_keymap(),
            audio: AudioState::Disabled,
            meters: MeterState::default(),
            ui: UiModel::new(),
            song_path: path,
            dirty: false,
            revision: 0,
            autosave: None,
            should_quit: false,
            now_ms: 0,
            last_tick_ms: 0,
            loops_wrapped: 0,
            playing: false,
            auditions: Vec::new(),
            piano: Piano::default(),
            midi: MidiState::default(),
            rec: Recording::default(),
            lane_hold: LaneHold::default(),
            export: None,
            gate_ms: DEFAULT_GATE_MS,
            policy: RecoveryPolicy::default(),
            restart_requested: false,
            #[cfg(test)]
            recorder: None,
        };
        app.ui.pattern = app.default_pattern();
        app.reset_cursor();
        app
    }

    /// A project driving a running engine. `device` describes the stream for the UI.
    #[must_use]
    pub fn with_audio(
        project: Project,
        path: Option<PathBuf>,
        handle: EngineHandle,
        device: String,
    ) -> Self {
        let mut app = Self::with_project(project, path);
        app.attach_audio(handle, device);
        app
    }

    /// A project whose audio device could not be opened.
    #[must_use]
    pub fn with_audio_error(project: Project, path: Option<PathBuf>, message: String) -> Self {
        let mut app = Self::with_project(project, path);
        app.audio = AudioState::Failed(message);
        app
    }

    /// Keeps recovery on the requested output: an output the user chose
    /// explicitly is never swapped for a default one (PLAN.md 2.6).
    pub fn pin_output(&mut self) {
        self.policy.pinned = true;
    }

    /// Connects (or reconnects) an engine and brings it up to date: the
    /// mixer and the whole score.
    pub fn attach_audio(&mut self, mut handle: EngineHandle, device: String) {
        self.finish_take();
        self.recording_on_new_engine();
        self.midi.new_engine(handle.take_live());
        self.audio = AudioState::Running(Box::new(Audio::new(handle, device, self.now_ms)));
        self.meters.reset();
        self.playing = false;
        self.auditions.clear();
        self.forget_keys();
        self.outbox.discard();
        self.sync_engine();
        self.flush();
    }

    /// A test app whose commands are recorded instead of sent.
    #[cfg(test)]
    pub(crate) fn recording(project: Project) -> Self {
        let mut app = Self::with_project(project, None);
        app.recorder = Some(crate::outbox::Recorder::unlimited());
        app.sync_engine();
        app.flush();
        app
    }

    /// A test app whose commands go to a real bare engine (the mirror test).
    #[cfg(test)]
    pub(crate) fn mirrored(project: Project) -> Self {
        let mut app = Self::with_project(project, None);
        app.recorder = Some(crate::outbox::Recorder::mirrored());
        app.sync_engine();
        app.flush();
        app
    }

    /// The sample rate of the connected engine, if there is one.
    pub(crate) fn engine_rate(&self) -> Option<u32> {
        #[cfg(test)]
        if self.recorder.is_some() {
            return Some(48_000);
        }
        match &self.audio {
            AudioState::Running(a) => Some(a.handle.sample_rate()),
            _ => None,
        }
    }

    /// Sends the engine everything it mirrors, as one batch: the mixer (every
    /// strip, instrument and the routing) and the whole score.
    pub(crate) fn sync_engine(&mut self) {
        self.sync_engine_after(Vec::new());
    }

    /// [`App::sync_engine`] with `lead` at the start of the same batch.
    pub(crate) fn sync_engine_after(&mut self, mut cmds: Vec<Command>) {
        // A resync ends every hold.
        self.lane_hold.release();
        let Some(sample_rate) = self.engine_rate() else {
            return;
        };
        // A resync, not a build: strips of an older project are removed.
        cmds.extend(engine::build::resync_commands(
            &self.project.mixer_snapshot(),
            sample_rate,
        ));
        cmds.extend(engine::build::routing_command(&self.project).ok());
        cmds.push(Command::SettleMixer);
        cmds.push(self.metronome_command());
        let dirty = Dirty {
            all_tracks: true,
            ..Dirty::default()
        };
        let score = self.compiler.compile(&self.project, &dirty, sample_rate);
        cmds.push(self.lane_hold.score_command(score));
        self.outbox.push_batch(cmds);
    }

    // ---- input -----------------------------------------------------------

    /// Sets the time used for undo coalescing, expiry and auditions. `tick`
    /// does this too; a frontend may call it before dispatching input.
    pub fn set_now_ms(&mut self, now_ms: u64) {
        self.now_ms = self.now_ms.max(now_ms);
    }

    /// The keymap scopes that apply to a key press right now.
    pub(crate) fn key_scopes(&self) -> Vec<Scope> {
        if let Some(overlay) = self.ui.overlay_scope() {
            vec![overlay]
        } else if self.ui.screen == Screen::Pattern && self.ui.roll.lane_focus {
            vec![Scope::Lane, Scope::Pattern, Scope::Global]
        } else if self.ui.screen == Screen::Mixer && self.ui.mixer.editor.is_some() {
            vec![Scope::MixerEditor, Scope::Global]
        } else if self.channel_patch().is_some() {
            self.channel_scopes()
        } else {
            vec![self.ui.screen.scope(), Scope::Global]
        }
    }

    /// Handles a key: command-line editing in command mode, otherwise the
    /// keymap. Unbound keys do nothing.
    pub fn dispatch_key(&mut self, chord: KeyChord) {
        self.ui.view_pinned = false;
        if self.ui.recover.is_some() && self.ui.viewport.too_small {
            self.unseen_question_key(chord);
            return;
        }
        if self.key_during_drag(chord) {
            return;
        }
        match self.ui.mode {
            Mode::Command => {
                self.command_key(chord);
                self.flush();
                return;
            }
            Mode::Text => {
                self.entry_key(chord);
                self.flush();
                return;
            }
            _ => {}
        }
        if self.play_key(chord) {
            self.flush();
            return;
        }
        let scopes = self.key_scopes();
        if let Some(action) = self
            .keymap
            .lookup_with_fallback(self.ui.mode, &scopes, chord)
        {
            self.dispatch(action);
        }
    }

    /// The recovery question takes all keys, but while the terminal is too
    /// small to show it only the keys that quit act, and every file stays.
    fn unseen_question_key(&mut self, chord: KeyChord) {
        let action = self.keymap.lookup(Mode::Normal, &[Scope::Global], chord);
        if matches!(action, Some(Action::Quit | Action::QuitForce)) {
            self.dispatch(Action::QuitForce);
        }
    }

    fn command_key(&mut self, chord: KeyChord) {
        let mods = chord.mods();
        let plain = !mods.ctrl && !mods.alt;
        match chord.key() {
            Key::Enter => self.run_command_line(),
            Key::Esc => self.close_command_line(),
            Key::Char('c') if mods.ctrl => self.close_command_line(),
            Key::Backspace => {
                if self.ui.command_line.pop().is_none() {
                    self.close_command_line();
                }
            }
            Key::Space if plain => self.ui.command_line.push(' '),
            Key::Char(c) if plain => self.ui.command_line.push(c),
            _ => {}
        }
    }

    pub(crate) fn close_command_line(&mut self) {
        self.ui.mode = Mode::Normal;
        self.ui.command_line.clear();
    }

    /// The single entry point for user intents.
    pub fn dispatch(&mut self, action: Action) {
        match action.scope_kind() {
            ActionKind::Instrument => self.dispatch_instrument(action),
            ActionKind::Pattern => self.dispatch_pattern(action),
            ActionKind::Arrangement => self.dispatch_arrangement(action),
            ActionKind::Mixer if self.channel_patch().is_some() => {
                self.dispatch_channel_mixer(action);
            }
            ActionKind::Mixer => self.dispatch_mixer(action),
            ActionKind::Global => self.dispatch_global(action),
        }
        self.revalidate_channel();
        self.end_keys_if_not_taken();
        self.tell_metronome();
        self.flush();
    }

    fn dispatch_global(&mut self, action: Action) {
        match action {
            Action::Quit => self.quit(false),
            Action::QuitForce => self.quit_keeping(),
            Action::Save => {
                self.write(None, false);
            }
            Action::ScreenNext => self.go_to(self.cycle(1)),
            Action::ScreenPrev => self.go_to(self.cycle(Screen::ALL.len() - 1)),
            Action::ScreenArrangement => self.go_to(Screen::Arrangement),
            Action::ScreenPattern => self.go_to(Screen::Pattern),
            Action::ScreenInstrument => self.go_to(Screen::Instrument),
            Action::ScreenMixer => self.go_to(Screen::Mixer),
            Action::TransportPlayStop => self.play_stop(),
            Action::TransportRecord => self.toggle_record(),
            Action::MetronomeCycle => self.cycle_metronome(),
            Action::TransportPlayFromCursor => self.play_from_cursor(),
            Action::TransportToStart => self.transport_to_start(),
            Action::TransportToggleLoop => self.toggle_loop(),
            Action::PatternNext => self.cycle_pattern(1),
            Action::PatternPrev => self.cycle_pattern(-1),
            Action::PickerOpen => self.picker_open(),
            Action::PickerUp => self.picker_move(-1),
            Action::PickerDown => self.picker_move(1),
            Action::PickerConfirm => self.picker_confirm(),
            Action::PickerCancel => self.picker_cancel(),
            Action::RecoverAccept => self.recover_accept(),
            Action::RecoverDelete => self.recover_delete(),
            Action::RecoverLater => self.recover_later(),
            Action::HelpToggle => self.toggle_help(),
            Action::HelpNextPage
            | Action::HelpPrevPage
            | Action::HelpDown
            | Action::HelpUp
            | Action::HelpHalfDown
            | Action::HelpHalfUp
            | Action::HelpTop
            | Action::HelpBottom => self.help_action(action),
            Action::CommandOpen => {
                self.leave_visual();
                self.ui.mode = Mode::Command;
                self.ui.command_line.clear();
            }
            Action::NormalMode => self.normal_mode(),
            Action::PianoToggle => self.toggle_piano(),
            Action::FollowToggle => self.follow_toggle(),
            Action::EditUndo => self.undo(),
            Action::EditRedo => self.redo(),
            Action::AudioRestart => self.request_audio_restart(),
            Action::ViewScrollUp => self.scroll_rows(-1),
            Action::ViewScrollDown => self.scroll_rows(1),
            Action::ViewScrollLeft => self.scroll_cols(-1),
            Action::ViewScrollRight => self.scroll_cols(1),
            // Pattern and Instrument actions go to their own handlers.
            _ => {}
        }
    }

    /// Shows `screen`; a selection does not outlive the Pattern screen.
    pub(crate) fn go_to(&mut self, screen: Screen) {
        self.leave_visual();
        let entering_mixer = screen == Screen::Mixer && self.ui.screen != Screen::Mixer;
        if self.ui.screen == Screen::Mixer && screen != Screen::Mixer {
            self.ui.mixer.editor = None;
        }
        let entering_arrangement =
            screen == Screen::Arrangement && self.ui.screen != Screen::Arrangement;
        self.ui.screen = screen;
        self.end_insert_on(screen);
        if entering_arrangement {
            self.arr_row_to_edited_track();
            self.ensure_arr_visible();
        }
        if entering_mixer {
            self.mixer_enter_screen();
        }
        self.sync_track_to_row();
        self.revalidate_channel();
    }

    fn cycle(&self, step: usize) -> Screen {
        let len = Screen::ALL.len();
        let current = Screen::ALL
            .iter()
            .position(|s| *s == self.ui.screen)
            .unwrap_or(0);
        Screen::ALL[(current + step) % len]
    }

    // ---- transport -------------------------------------------------------

    fn play_stop(&mut self) {
        if self.engine_rate().is_none() {
            self.set_error("Audio is not running: nothing to play");
        } else if self.playing {
            self.end_take();
            self.end_live_auditions_before_all_off();
            self.playing = false;
            self.send_transport(TransportCmd::Stop);
        } else {
            self.start_playing();
            self.send_transport(TransportCmd::Play);
        }
    }

    /// Also ends auditions now: their note-offs would otherwise land during
    /// playback and cut sequencer notes of the same pitch short. Notes played
    /// in piano mode stay.
    pub(crate) fn start_playing(&mut self) {
        self.playing = true;
        self.loops_wrapped = 0;
        self.end_auditions_where(|a| !a.live);
    }

    /// A Stop or Seek during playback releases every voice in the engine, so
    /// the gated notes played by hand are over: forgetting them lets the next
    /// tap of the same key start a note instead of extending a silent one.
    pub(crate) fn end_live_auditions_before_all_off(&mut self) {
        if self.playing {
            self.end_auditions_where(|a| a.live);
        }
    }

    /// Sends the note-off of every audition due at `now` and forgets it.
    fn end_auditions(&mut self, now: u64) {
        self.end_auditions_where(|a| a.off_at_ms <= now);
    }

    /// Sends the note-off of every audition `due` selects and forgets it.
    pub(crate) fn end_auditions_where(&mut self, due: impl Fn(&Audition) -> bool) {
        let (ended, kept): (Vec<Audition>, Vec<Audition>) = self.auditions.drain(..).partition(due);
        self.auditions = kept;
        for audition in ended {
            self.outbox.push(Command::NoteOff {
                track: audition.track,
                pitch: audition.pitch,
            });
        }
    }

    fn play_from_cursor(&mut self) {
        if self.engine_rate().is_none() {
            self.set_error("Audio is not running: nothing to play");
            return;
        }
        let Some(tick) = self.play_cursor_tick() else {
            return;
        };
        self.finish_take();
        self.end_live_auditions_before_all_off();
        let mut cmds = vec![self.lane_hold.transport_command(TransportCmd::Seek(tick))];
        if !self.playing {
            self.start_playing();
            cmds.push(self.lane_hold.transport_command(TransportCmd::Play));
        }
        self.outbox.push_batch(cmds);
    }

    fn transport_to_start(&mut self) {
        if matches!(self.audio, AudioState::Recovering(_)) {
            self.resume_from_start();
            self.set_status("Audio is reconnecting: playback will resume at the start");
        } else if self.engine_rate().is_none() {
            self.set_error("Audio is not running: nothing to seek");
        } else {
            self.finish_take();
            self.resume_from_start();
            self.end_live_auditions_before_all_off();
            self.send_transport(TransportCmd::Seek(0));
        }
    }

    // ---- frame update ----------------------------------------------------

    /// Called once per frame with a monotonic time in milliseconds. Polls the
    /// engine's events, frees what it retired, ends auditions, applies meter
    /// ballistics and flushes the outbox. Cheap.
    pub fn tick(&mut self, now_ms: u64) {
        let dt_s = now_ms.saturating_sub(self.last_tick_ms) as f32 / 1000.0;
        self.last_tick_ms = self.last_tick_ms.max(now_ms);
        self.now_ms = self.now_ms.max(now_ms);
        self.apply_pending_drag();
        self.let_go_of_knobs();
        self.end_auditions(self.now_ms);
        self.end_keys_if_not_taken();
        self.follow_playhead();
        self.follow_engine();
        self.poll_export();
        self.autosave_tick();
        if let AudioState::Running(a) = &mut self.audio {
            a.handle.collect_garbage(); // frees what the audio thread retired
            let shared = &a.handle.shared;
            let cpu = shared.take_cpu_load();
            a.cpu = if cpu > a.cpu {
                cpu
            } else {
                a.cpu + (cpu - a.cpu) * (dt_s * 4.0).min(1.0)
            };
        }
        self.poll_meters(dt_s);
        self.flush();
    }

    /// Takes every live strip's meter once and advances the ballistics. The
    /// only reader of the engine's meter slots: each `take` resets its peaks.
    pub(crate) fn poll_meters(&mut self, dt_s: f32) {
        let AudioState::Running(a) = &self.audio else {
            // No engine to read: the strips go dark rather than freeze at
            // their last levels (a new engine starts afresh anyway).
            self.meters.reset();
            return;
        };
        let live = self.live_slots();
        let bank = &a.handle.shared.meters;
        self.meters.poll(dt_s, &live, |i| match i {
            0..RETURN_BASE => bank.track(i).take(),
            RETURN_BASE..MASTER_INDEX => bank.return_(i - RETURN_BASE).take(),
            _ => bank.master().take(),
        });
    }

    /// The strips that exist, by routing-table index, with their ids.
    fn live_slots(&self) -> LiveSlots {
        let mut live = [None; STRIP_COUNT];
        let tracks = self
            .project
            .tracks
            .iter()
            .map(|t| (TRACK_BASE + usize::from(t.slot.0), t.id.0));
        let returns = self
            .project
            .mixer
            .returns
            .iter()
            .map(|r| (RETURN_BASE + usize::from(r.slot.0), r.id.0));
        for (i, id) in tracks.chain(returns).chain([(MASTER_INDEX, 0)]) {
            if let Some(l) = live.get_mut(i) {
                *l = Some(id);
            }
        }
        live
    }

    /// Sends what the engine queue has room for; without audio, discards.
    pub(crate) fn flush(&mut self) {
        #[cfg(test)]
        if let Some(recorder) = &mut self.recorder {
            self.outbox.flush(recorder);
            return;
        }
        match &mut self.audio {
            AudioState::Running(a) => {
                let seek = self.outbox.last_seek();
                self.outbox.flush(&mut a.handle);
                if let Some(tick) = seek {
                    let frames = a.handle.shared.frames_rendered();
                    a.pending_seek = Some(PendingSeek { tick, frames });
                }
            }
            _ => self.outbox.discard(),
        }
    }

    // ---- status ----------------------------------------------------------

    /// Shows a message in the status line for a few seconds.
    pub(crate) fn set_status(&mut self, message: impl Into<String>) {
        self.ui.status = Some((message.into(), self.now_ms + STATUS_MS));
        self.ui.status_error = false;
    }

    /// Shows a failure in the status line (see [`App::status_is_error`]).
    pub(crate) fn set_error(&mut self, message: impl Into<String>) {
        self.set_status(message);
        self.ui.status_error = true;
    }

    /// Whether the latest status message reports a failure and is still shown
    /// (a message past its expiry is no longer an error; the audio
    /// supervisor's sticky status expires at `u64::MAX` and sets no flag).
    #[must_use]
    pub fn status_is_error(&self) -> bool {
        self.ui.status_error
            && self
                .ui
                .status
                .as_ref()
                .is_some_and(|(_, expiry_ms)| self.now_ms < *expiry_ms)
    }

    // ---- small queries ----------------------------------------------------

    /// Tells the app what the frontend can show, so it can scroll.
    pub fn set_viewport(&mut self, viewport: Viewport) {
        let viewport = Viewport {
            roll_rows: viewport.roll_rows.max(1),
            roll_cols: viewport.roll_cols.max(1),
            arr_cols: viewport.arr_cols.max(1),
            arr_tracks: viewport.arr_tracks.max(1),
            inst_rows: viewport.inst_rows.max(1),
            help_rows: viewport.help_rows.max(1),
            mixer: MixerViewport {
                strips: viewport.mixer.strips.max(1),
                strips_with_editor: viewport.mixer.strips_with_editor.max(1),
                ..viewport.mixer
            },
            ..viewport
        };
        // Frontends report every frame: only a real change (a resize) may
        // scroll, or the page follow chose for the playhead is undone.
        if viewport != self.ui.viewport {
            self.ui.viewport = viewport;
            self.drag_cancel();
            self.ui.view_pinned = false;
            self.ensure_cursor_visible();
            self.ensure_arr_visible();
            self.revalidate_mixer();
            self.instrument_reveal();
            self.clamp_help();
        }
    }

    /// Where the song was loaded from or saved to.
    #[must_use]
    pub fn song_path(&self) -> Option<&Path> {
        self.song_path.as_deref()
    }

    /// Whether the song changed since it was loaded or saved.
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }
}
