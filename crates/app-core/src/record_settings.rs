//! What can be set about recording (`:countin`, `:metronome`, `:recq`,
//! `:latency`), the metronome the engine is told of and what the transport
//! bar shows of both.

use engine::Command;
use project::timing::{PPQ, Tick};

use crate::app::{App, AudioState};
use crate::command_line::{LatencySetting, RecordCommand, parse_switch};

/// Most bars of count-in `:countin` takes.
pub(crate) const MAX_COUNT_IN_BARS: u8 = 4;
/// Most milliseconds `:latency` takes.
pub(crate) const MAX_LATENCY_MS: u32 = 1000;
/// When the metronome clicks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum MetronomeMode {
    Off,
    /// During the count-in and while recording.
    #[default]
    Rec,
    /// Whenever the transport runs.
    On,
}

impl MetronomeMode {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Rec => "rec",
            Self::On => "on",
        }
    }

    const fn next(self) -> Self {
        match self {
            Self::Off => Self::Rec,
            Self::Rec => Self::On,
            Self::On => Self::Off,
        }
    }
}

/// The recording settings of this session.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Settings {
    pub(crate) count_in_bars: u8,
    pub(crate) metronome: MetronomeMode,
    /// Snap note starts while recording (`:recq`).
    pub(crate) quantize: bool,
    pub(crate) latency: LatencySetting,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            count_in_bars: 1,
            metronome: MetronomeMode::default(),
            quantize: false,
            latency: LatencySetting::Auto,
        }
    }
}

/// What `Command::SetMetronome` says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Click {
    on: bool,
    beat_ticks: u32,
    beats_per_bar: u8,
}

impl From<Click> for Command {
    fn from(click: Click) -> Self {
        Command::SetMetronome {
            on: click.on,
            beat_ticks: click.beat_ticks,
            beats_per_bar: click.beats_per_bar,
        }
    }
}

/// The commands of recording, each with an optional argument.
pub(crate) fn parse_command(name: &str, arg: &str) -> Result<RecordCommand, String> {
    let shown = arg.is_empty();
    match name {
        "countin" => {
            let bars = arg.parse::<u8>().ok().filter(|n| *n <= MAX_COUNT_IN_BARS);
            (shown || bars.is_some())
                .then_some(RecordCommand::CountIn(bars))
                .ok_or_else(|| format!("usage: countin [0-{MAX_COUNT_IN_BARS}]"))
        }
        "metronome" => {
            let modes = [MetronomeMode::Off, MetronomeMode::Rec, MetronomeMode::On];
            let mode = modes.into_iter().find(|m| m.label() == arg);
            (shown || mode.is_some())
                .then_some(RecordCommand::Metronome(mode))
                .ok_or_else(|| "usage: metronome [off|rec|on]".to_owned())
        }
        "recq" => parse_switch(arg)
            .map(RecordCommand::Quantize)
            .ok_or_else(|| "usage: recq [on|off]".to_owned()),
        _ => {
            let ms = arg.parse::<u32>().ok().filter(|n| *n <= MAX_LATENCY_MS);
            let latency = match arg {
                "auto" => Some(LatencySetting::Auto),
                _ => ms.map(LatencySetting::Ms),
            };
            (shown || latency.is_some())
                .then_some(RecordCommand::Latency(latency))
                .ok_or_else(|| format!("usage: latency [0-{MAX_LATENCY_MS}|auto]"))
        }
    }
}

impl App {
    /// How late a key is: the output's and the limiter's delay, or what
    /// `:latency` says.
    pub(crate) fn latency_frames(&self) -> i64 {
        let AudioState::Running(a) = &self.audio else {
            return 0;
        };
        match self.rec.settings.latency {
            LatencySetting::Ms(ms) => i64::from(ms) * i64::from(a.handle.sample_rate()) / 1000,
            LatencySetting::Auto => {
                i64::from(a.handle.limiter_latency_frames())
                    + i64::from(a.handle.shared.output_latency_frames())
            }
        }
    }

    pub(crate) fn beat_ticks(&self) -> Tick {
        PPQ * 4 / i64::from(self.project.timing.time_signature.1.max(1))
    }

    fn click(&self) -> Click {
        let on = match self.rec.settings.metronome {
            MetronomeMode::Off => false,
            // A punch-out leaves the count-in running, so it clicks to its end.
            MetronomeMode::Rec => self.recording_now() || self.count_in_ticks() > 0,
            MetronomeMode::On => true,
        };
        Click {
            on,
            beat_ticks: u32::try_from(self.beat_ticks()).unwrap_or(u32::MAX),
            beats_per_bar: self.project.timing.time_signature.0,
        }
    }

    /// The metronome command for an engine that is being brought up to date.
    pub(crate) fn metronome_command(&mut self) -> Command {
        let click = self.click();
        self.rec.sent = Some(click);
        click.into()
    }

    /// The command, if the engine was last told something else.
    pub(crate) fn metronome_change(&mut self) -> Option<Command> {
        let click = self.click();
        (self.rec.sent != Some(click)).then(|| self.metronome_command())
    }

    /// Sends the metronome whenever it has changed: a setting, the time
    /// signature, a take starting or ending.
    pub(crate) fn tell_metronome(&mut self) {
        if self.engine_rate().is_some()
            && let Some(command) = self.metronome_change()
        {
            self.outbox.push(command);
        }
    }

    pub(crate) fn cycle_metronome(&mut self) {
        self.set_metronome(self.rec.settings.metronome.next());
    }

    fn set_metronome(&mut self, mode: MetronomeMode) {
        self.rec.settings.metronome = mode;
        self.say_metronome();
    }

    fn say_metronome(&mut self) {
        let mode = self.rec.settings.metronome.label();
        self.set_status(format!("Metronome: {mode}"));
    }

    /// `:countin`, `:metronome`, `:recq` and `:latency`; without an argument
    /// they show the setting.
    pub(crate) fn record_command(&mut self, command: RecordCommand) {
        match command {
            RecordCommand::CountIn(bars) => {
                let settings = &mut self.rec.settings;
                settings.count_in_bars = bars.unwrap_or(settings.count_in_bars);
                let bars = settings.count_in_bars;
                let s = if bars == 1 { "" } else { "s" };
                self.set_status(format!("Count-in: {bars} bar{s}"));
            }
            RecordCommand::Metronome(mode) => match mode {
                Some(mode) => self.set_metronome(mode),
                None => self.say_metronome(),
            },
            RecordCommand::Quantize(on) => {
                let settings = &mut self.rec.settings;
                settings.quantize = on.unwrap_or(settings.quantize);
                let state = if settings.quantize { "on" } else { "off" };
                self.set_status(format!("Record quantize {state}"));
            }
            RecordCommand::Latency(latency) => self.set_latency(latency),
        }
    }

    fn set_latency(&mut self, latency: Option<LatencySetting>) {
        if let Some(latency) = latency {
            self.rec.settings.latency = latency;
        }
        let text = match self.rec.settings.latency {
            LatencySetting::Ms(ms) => format!("Latency: {ms} ms"),
            LatencySetting::Auto => match self.engine_rate() {
                Some(rate) => {
                    let ms = self.latency_frames() * 1000 / i64::from(rate.max(1));
                    format!("Latency: auto ({ms} ms)")
                }
                None => "Latency: auto".to_owned(),
            },
        };
        self.set_status(text);
    }

    /// Beats left of the count-in, if one is running.
    pub(crate) fn count_in_beats(&self) -> Option<i64> {
        let ticks = self.count_in_ticks();
        let beat = self.beat_ticks().max(1);
        (ticks > 0).then(|| (ticks + beat - 1) / beat)
    }

    /// Whether the metronome clicks whenever the transport runs.
    pub(crate) fn click_always(&self) -> bool {
        self.rec.settings.metronome == MetronomeMode::On
    }
}
