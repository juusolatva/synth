use engine::{Command, EngineHandle, StreamErrorCode};
use project::ids::{ParamId, strip};

/// The top-level screens (PLAN.md 6.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Screen {
    #[default]
    Arrangement,
    Pattern,
    Instrument,
    Mixer,
}

impl Screen {
    /// All screens in tab order.
    pub const ALL: [Self; 4] = [
        Self::Arrangement,
        Self::Pattern,
        Self::Instrument,
        Self::Mixer,
    ];

    /// Short label for tabs and the status line.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Arrangement => "Arr",
            Self::Pattern => "Pat",
            Self::Instrument => "Inst",
            Self::Mixer => "Mix",
        }
    }
}

/// Semantic user intents. Frontends map keys and mouse events to these.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Action {
    Quit,
    ShowScreen(Screen),
    NextScreen,
    PrevScreen,
    /// M1 test tone: start or stop it.
    ToggleTone,
    /// M1 test tone: change pitch by this many semitones.
    TransposeTone(i8),
    /// Change the master fader by this many dB.
    NudgeMasterFader(f32),
}

/// Master fader range in dB (PLAN.md 5.2). The bottom of the range is silence.
pub const FADER_MIN_DB: f32 = -60.0;
pub const FADER_MAX_DB: f32 = 6.0;

/// Peak meter fall rate in dB per second (PLAN.md 5.5: the UI owns ballistics).
const METER_FALL_DB_PER_S: f32 = 20.0;
const METER_FLOOR_DB: f32 = -60.0;

/// Audio state as the UI sees it.
#[derive(Debug, Clone, PartialEq)]
pub enum AudioView {
    Disabled,
    Failed(String),
    Running {
        device: String,
        tone_on: bool,
        tone_pitch: u8,
        fader_db: f32,
        /// Displayed peak in dBFS after ballistics, `METER_FLOOR_DB` when silent.
        peak_db: f32,
        cpu: f32,
        xruns: u32,
        stream_error: Option<StreamErrorCode>,
    },
}

/// Read-only data a frontend needs to draw one frame.
#[derive(Debug, Clone, PartialEq)]
pub struct ViewSnapshot {
    pub title: String,
    pub screen: Screen,
    pub status: String,
    pub audio: AudioView,
}

#[derive(Debug)]
struct Audio {
    handle: EngineHandle,
    device: String,
    tone_on: bool,
    tone_pitch: u8,
    fader_db: f32,
    peak_db: f32,
    cpu: f32,
}

#[derive(Debug, Default)]
enum AudioState {
    #[default]
    Disabled,
    Failed(String),
    Running(Box<Audio>),
}

/// Application state. Later milestones add the project, undo history and outbox.
#[derive(Debug, Default)]
pub struct App {
    screen: Screen,
    should_quit: bool,
    audio: AudioState,
}

impl App {
    /// An app without audio.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// An app driving a running engine. `device` describes the stream for the UI.
    #[must_use]
    pub fn with_audio(handle: EngineHandle, device: String) -> Self {
        Self {
            audio: AudioState::Running(Box::new(Audio {
                handle,
                device,
                tone_on: false,
                tone_pitch: 69,
                fader_db: 0.0,
                peak_db: METER_FLOOR_DB,
                cpu: 0.0,
            })),
            ..Self::default()
        }
    }

    /// An app whose audio device could not be opened.
    #[must_use]
    pub fn with_audio_error(message: String) -> Self {
        Self {
            audio: AudioState::Failed(message),
            ..Self::default()
        }
    }

    /// The single entry point for user input.
    pub fn dispatch(&mut self, action: Action) {
        match action {
            Action::Quit => {
                if let AudioState::Running(a) = &mut self.audio {
                    let _ = a.handle.send(Command::Panic);
                }
                self.should_quit = true;
            }
            Action::ShowScreen(screen) => self.screen = screen,
            Action::NextScreen => self.screen = self.cycle(1),
            Action::PrevScreen => self.screen = self.cycle(Screen::ALL.len() - 1),
            Action::ToggleTone => {
                if let AudioState::Running(a) = &mut self.audio {
                    a.tone_on = !a.tone_on;
                    let cmd = if a.tone_on {
                        Command::NoteOn {
                            track: 0,
                            pitch: a.tone_pitch,
                            vel: 110,
                        }
                    } else {
                        Command::NoteOff {
                            track: 0,
                            pitch: a.tone_pitch,
                        }
                    };
                    let _ = a.handle.send(cmd);
                }
            }
            Action::TransposeTone(semis) => {
                if let AudioState::Running(a) = &mut self.audio {
                    a.tone_pitch =
                        (i16::from(a.tone_pitch) + i16::from(semis)).clamp(21, 108) as u8;
                    if a.tone_on {
                        let _ = a.handle.send(Command::NoteOn {
                            track: 0,
                            pitch: a.tone_pitch,
                            vel: 110,
                        });
                    }
                }
            }
            Action::NudgeMasterFader(db) => {
                if let AudioState::Running(a) = &mut self.audio {
                    a.fader_db = (a.fader_db + db).clamp(FADER_MIN_DB, FADER_MAX_DB);
                    // The bottom of the fader is silence, not just -60 dB.
                    let value = if a.fader_db <= FADER_MIN_DB {
                        dsp::db::SILENCE_DB
                    } else {
                        a.fader_db
                    };
                    let _ = a.handle.send(Command::SetParam {
                        id: ParamId::master(strip::FADER_DB),
                        value,
                    });
                }
            }
        }
    }

    /// Called once per frame with the time since the previous call. Reads the
    /// engine's published state and applies meter ballistics.
    pub fn tick(&mut self, dt_s: f32) {
        if let AudioState::Running(a) = &mut self.audio {
            a.handle.collect_garbage(); // frees what the audio thread retired
            let shared = &a.handle.shared;
            let new_peak = dsp::db::gain_to_db(shared.take_master_peak()).max(METER_FLOOR_DB);
            let fallen = (a.peak_db - METER_FALL_DB_PER_S * dt_s.max(0.0)).max(METER_FLOOR_DB);
            a.peak_db = new_peak.max(fallen);
            let cpu = shared.take_cpu_load();
            a.cpu = if cpu > a.cpu {
                cpu
            } else {
                a.cpu + (cpu - a.cpu) * (dt_s * 4.0).min(1.0)
            };
        }
    }

    #[must_use]
    pub fn should_quit(&self) -> bool {
        self.should_quit
    }

    #[must_use]
    pub fn view(&self) -> ViewSnapshot {
        let audio = match &self.audio {
            AudioState::Disabled => AudioView::Disabled,
            AudioState::Failed(msg) => AudioView::Failed(msg.clone()),
            AudioState::Running(a) => {
                let err = a.handle.shared.stream_error();
                AudioView::Running {
                    device: a.device.clone(),
                    tone_on: a.tone_on,
                    tone_pitch: a.tone_pitch,
                    fader_db: a.fader_db,
                    peak_db: a.peak_db,
                    cpu: a.cpu,
                    xruns: a.handle.shared.xruns(),
                    stream_error: (err != StreamErrorCode::None).then_some(err),
                }
            }
        };
        let keys = if matches!(audio, AudioView::Running { .. }) {
            "Space:tone  [ ]:semitone  { }:octave  - +:fader  1-4/Tab:screens  q:quit"
        } else {
            "1-4/Tab:screens  q:quit"
        };
        ViewSnapshot {
            title: "synth".to_owned(),
            screen: self.screen,
            status: format!("NORMAL  {}    {keys}", self.screen.label()),
            audio,
        }
    }

    fn cycle(&self, step: usize) -> Screen {
        let len = Screen::ALL.len();
        let current = Screen::ALL
            .iter()
            .position(|s| *s == self.screen)
            .unwrap_or(0);
        Screen::ALL[(current + step) % len]
    }
}

/// Scientific pitch name, e.g. 69 -> "A4", 61 -> "C#4".
#[must_use]
pub fn note_name(pitch: u8) -> String {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    format!(
        "{}{}",
        NAMES[usize::from(pitch % 12)],
        i32::from(pitch / 12) - 1
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::{Engine, EngineConfig};

    fn running() -> (App, Engine) {
        let (engine, handle) = Engine::new(EngineConfig {
            sample_rate: 48_000,
        });
        (App::with_audio(handle, "test device".into()), engine)
    }

    fn render(engine: &mut Engine, frames: usize) -> Vec<f32> {
        engine::offline::render(engine, frames, 256)
    }

    #[test]
    fn tick_frees_what_the_audio_thread_retires() {
        let (mut app, mut engine) = running();
        // 1200 swaps are more than the garbage queue and pending ring hold
        // (1024 + 16), so any that tick fails to collect would be leaked.
        for _ in 0..12 {
            let AudioState::Running(a) = &mut app.audio else {
                panic!("audio is running");
            };
            for _ in 0..100 {
                let swap = engine::PatchSwap {
                    track: 0,
                    patch: engine::synth::SynthPatch::default(),
                };
                a.handle
                    .send(Command::SetPatch(Box::new(swap)))
                    .expect("command queue has room");
            }
            render(&mut engine, 64);
            app.tick(0.016);
        }
        let AudioState::Running(a) = &app.audio else {
            panic!("audio is running");
        };
        assert_eq!(a.handle.shared.leaked_garbage(), 0);
    }

    #[test]
    fn starts_on_arrangement_and_running() {
        let app = App::new();
        assert!(!app.should_quit());
        assert_eq!(app.view().screen, Screen::Arrangement);
        assert_eq!(app.view().audio, AudioView::Disabled);
    }

    #[test]
    fn quit_sets_flag() {
        let mut app = App::new();
        app.dispatch(Action::Quit);
        assert!(app.should_quit());
    }

    #[test]
    fn screen_navigation_wraps() {
        let mut app = App::new();
        app.dispatch(Action::PrevScreen);
        assert_eq!(app.view().screen, Screen::Mixer);
        app.dispatch(Action::NextScreen);
        assert_eq!(app.view().screen, Screen::Arrangement);
        app.dispatch(Action::ShowScreen(Screen::Instrument));
        assert_eq!(app.view().screen, Screen::Instrument);
        for _ in 0..4 {
            app.dispatch(Action::NextScreen);
        }
        assert_eq!(app.view().screen, Screen::Instrument);
    }

    #[test]
    fn audio_actions_without_audio_are_ignored() {
        let mut app = App::with_audio_error("no device".into());
        app.dispatch(Action::ToggleTone);
        app.dispatch(Action::NudgeMasterFader(3.0));
        app.tick(0.016);
        assert_eq!(app.view().audio, AudioView::Failed("no device".into()));
    }

    #[test]
    fn tone_toggle_reaches_the_engine() {
        let (mut app, mut engine) = running();
        assert!(
            app.view().status.contains("Space:tone"),
            "key hints include the tone keys"
        );
        assert!(
            !App::new().view().status.contains("Space:tone"),
            "but not without audio"
        );
        app.dispatch(Action::ToggleTone);
        assert!(render(&mut engine, 4800).iter().any(|&x| x != 0.0));
        app.dispatch(Action::ToggleTone);
        render(&mut engine, 24_000); // the default patch releases over 250 ms
        assert!(render(&mut engine, 4800).iter().all(|&x| x == 0.0));
    }

    #[test]
    fn transpose_clamps_to_piano_range_and_retunes() {
        let (mut app, _engine) = running();
        app.dispatch(Action::TransposeTone(100));
        let AudioView::Running { tone_pitch, .. } = app.view().audio else {
            panic!()
        };
        assert_eq!(tone_pitch, 108);
        for _ in 0..20 {
            app.dispatch(Action::TransposeTone(-12));
        }
        let AudioView::Running { tone_pitch, .. } = app.view().audio else {
            panic!()
        };
        assert_eq!(tone_pitch, 21);
    }

    #[test]
    fn fader_clamps_and_bottom_is_silence() {
        let (mut app, mut engine) = running();
        app.dispatch(Action::NudgeMasterFader(50.0));
        let AudioView::Running { fader_db, .. } = app.view().audio else {
            panic!()
        };
        assert_eq!(fader_db, FADER_MAX_DB);
        app.dispatch(Action::NudgeMasterFader(-500.0));
        app.dispatch(Action::ToggleTone);
        render(&mut engine, 48_000);
        assert!(
            render(&mut engine, 4800).iter().all(|&x| x == 0.0),
            "fader at the bottom is silent"
        );
    }

    #[test]
    fn meter_follows_peaks_and_falls_at_20_db_per_second() {
        let (mut app, mut engine) = running();
        app.dispatch(Action::ToggleTone);
        render(&mut engine, 9600);
        app.tick(0.016);
        let AudioView::Running { peak_db, .. } = app.view().audio else {
            panic!()
        };
        assert!(
            (-14.0..=-11.0).contains(&peak_db),
            "tone peaks near -12 dBFS, got {peak_db}"
        );
        app.tick(0.5); // no new audio: falls 10 dB
        let AudioView::Running {
            peak_db: fallen, ..
        } = app.view().audio
        else {
            panic!()
        };
        assert!(
            (fallen - (peak_db - 10.0)).abs() < 1e-3,
            "{peak_db} -> {fallen}"
        );
    }

    #[test]
    fn note_names() {
        assert_eq!(note_name(69), "A4");
        assert_eq!(note_name(60), "C4");
        assert_eq!(note_name(61), "C#4");
        assert_eq!(note_name(21), "A0");
        assert_eq!(note_name(0), "C-1");
    }
}
