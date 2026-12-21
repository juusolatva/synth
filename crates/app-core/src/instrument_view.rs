//! The Instrument screen's view (PLAN.md 6.4): the parameter rows with their
//! values, the curves, and the unit conversions between what the table
//! stores (`ids::synth` units) and what the screen shows and accepts.
//!
//! Display units are fixed per row, never switched by magnitude: Hz, ms (all
//! times), dB, semitones, cents, octaves. The curves are in model units; the
//! frontend draws them.

use dsp::adsr::{self, AdsrParams};
use dsp::svf::{self, MagnitudeQuery};
use project::patch::{AdsrSpec, FilterMode, OscSpec, PatchSpec, Wave};
use project::patch_param::{
    ParamScale, ParamUnit, PatchParamDesc, Section as ParamSection, rows_for,
};

use crate::app::App;
use crate::view::{Curve, InstrumentView, ParamRowView};

/// Sample rate of the filter curve while no engine runs. Display-only
/// preview; never used for audio.
const DISPLAY_SAMPLE_RATE: u32 = 48_000;
/// Points of an envelope and of the filter curve.
const CURVE_POINTS: usize = 120;
/// Points of the one-cycle waveform preview.
const WAVE_POINTS: usize = 64;
/// How long the envelope preview holds the sustain before the note-off.
const ENV_HOLD_S: f32 = 0.5;
/// The filter curve spans these levels (dB) from the bottom to the top.
const FILTER_DB_RANGE: (f32, f32) = (-36.0, 18.0);
/// The filter curve spans 20 Hz to this, or 0.49 of the sample rate if lower.
const FILTER_MIN_HZ: f32 = 20.0;
const FILTER_MAX_HZ: f32 = 20_000.0;
/// First time of the envelope axis (see `dsp::adsr::shape`).
const ENV_MIN_T_S: f32 = 0.001;

/// The name of a section as its header shows it.
fn section_label(section: ParamSection) -> &'static str {
    match section {
        ParamSection::Global => "GLOBAL",
        ParamSection::Osc => "OSC",
        ParamSection::Filter => "FILTER",
        ParamSection::Env => "ENV",
        ParamSection::Lfo => "LFO",
        ParamSection::Mod => "MOD",
    }
}

/// The name of a row: oscillator rows start with `Osc N`.
pub(crate) fn row_label(row: &PatchParamDesc) -> String {
    match row.osc {
        Some(i) => format!("Osc {} {}", i + 1, row.name),
        None => row.name.to_owned(),
    }
}

/// A stored value in the unit the row is shown and typed in.
pub(crate) fn to_display(unit: ParamUnit, stored: f32) -> f32 {
    match unit {
        ParamUnit::Ms => stored * 1000.0,
        _ => stored,
    }
}

/// A value typed in the row's unit, in stored units.
pub(crate) fn from_display(unit: ParamUnit, shown: f32) -> f32 {
    match unit {
        ParamUnit::Ms => shown / 1000.0,
        _ => shown,
    }
}

/// A time in ms: no decimals from 100 up, else one.
fn compact_ms(v: f32) -> String {
    if v.abs() >= 100.0 {
        format!("{v:.0}")
    } else {
        format!("{v:.1}")
    }
}

/// A frequency with about three significant digits: no decimals from 100 up,
/// one from 10, two from 1 and three below 1, so an LFO rate of 0.01 Hz and
/// its fine steps stay distinct. At most 5 digits up to 99999 Hz.
fn compact_hz(v: f32) -> String {
    let decimals = match v.abs() {
        a if a >= 100.0 => 0,
        a if a >= 10.0 => 1,
        a if a >= 1.0 => 2,
        _ => 3,
    };
    format!("{v:.decimals$}")
}

/// The name of choice `v` of `names`, clamped into the list.
fn choice_name(names: &[&'static str], v: f32) -> &'static str {
    let last = names.len().saturating_sub(1);
    names
        .get((v.max(0.0) as usize).min(last))
        .copied()
        .unwrap_or("")
}

/// A stored value as the list shows it, with its unit: `1500 Hz`, `12.5 ms`,
/// `Saw`, `On`.
pub(crate) fn format_value(row: &PatchParamDesc, stored: f32) -> String {
    let shown = to_display(row.unit, stored);
    match row.unit {
        ParamUnit::Hz => format!("{} Hz", compact_hz(shown)),
        ParamUnit::Ms | ParamUnit::StoredMs => format!("{} ms", compact_ms(shown)),
        ParamUnit::Db => format!("{shown:.1} dB"),
        ParamUnit::Semis => format!("{shown:.1} st"),
        ParamUnit::Octaves => format!("{shown:.2} oct"),
        ParamUnit::Cents => format!("{shown:.0} ct"),
        ParamUnit::Choice(names) => choice_name(names, stored).to_owned(),
        ParamUnit::Toggle => if stored >= 0.5 { "On" } else { "Off" }.to_owned(),
        ParamUnit::None if row.scale == ParamScale::Stepped => format!("{shown:.0}"),
        ParamUnit::None => format!("{shown:.2}"),
    }
}

/// What the entry prompt says the row takes: its unit, or the range.
fn unit_hint(row: &PatchParamDesc) -> String {
    match row.unit {
        ParamUnit::Hz => "Hz".to_owned(),
        ParamUnit::Ms | ParamUnit::StoredMs => "ms".to_owned(),
        ParamUnit::Db => "dB".to_owned(),
        ParamUnit::Semis => "semitones".to_owned(),
        ParamUnit::Octaves => "octaves".to_owned(),
        ParamUnit::Cents => "cents".to_owned(),
        ParamUnit::Choice(names) => format!("0-{} or name", names.len().saturating_sub(1)),
        ParamUnit::Toggle => "0/1/on/off".to_owned(),
        ParamUnit::None => format!("{}-{}", row.min, row.max),
    }
}

/// The typed-entry prompt of a row, e.g. `Cutoff (Hz)> `.
pub(crate) fn prompt(row: &PatchParamDesc) -> String {
    format!("{} ({})> ", row_label(row), unit_hint(row))
}

/// Where `stored` lies in the range of `row`, 0..=1 (log rows on a log axis).
fn fill(row: &PatchParamDesc, stored: f32) -> f32 {
    let span = row.max - row.min;
    let f = if row.scale == ParamScale::Log && row.min > 0.0 {
        (stored / row.min).ln() / (row.max / row.min).ln()
    } else if span > 0.0 {
        (stored - row.min) / span
    } else {
        0.0
    };
    if f.is_finite() {
        f.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn is_default(row: &PatchParamDesc, stored: f32) -> bool {
    (stored - row.default).abs() <= f32::EPSILON * row.default.abs().max(1.0)
}

/// The list: a header at the start of each section, then its parameters.
/// Returns the rows and the index in them of parameter `selected`.
fn param_rows(patch: &PatchSpec, selected: usize) -> (Vec<ParamRowView>, usize) {
    let mut rows: Vec<ParamRowView> = Vec::new();
    let mut at = 0;
    let mut section = None;
    for (i, row) in rows_for(patch).enumerate() {
        if section != Some(row.section) {
            section = Some(row.section);
            rows.push(ParamRowView {
                section: row.section,
                label: section_label(row.section).to_owned(),
                value_text: String::new(),
                fill: 0.0,
                is_default: true,
                header: true,
            });
        }
        let stored = patch.get_param(row.id).unwrap_or(row.default);
        if i == selected {
            at = rows.len();
        }
        rows.push(ParamRowView {
            section: row.section,
            label: row_label(row),
            value_text: format_value(row, stored),
            fill: fill(row, stored),
            is_default: is_default(row, stored),
            header: false,
        });
    }
    (rows, at)
}

/// The log time axis of the envelope plot, from 1 ms to its end.
#[derive(Clone, Copy)]
struct TimeAxis {
    end_s: f32,
}

impl TimeAxis {
    /// Position of `t_s` on the axis, 0..=1.
    fn x(self, t_s: f32) -> f32 {
        let span = (self.end_s / ENV_MIN_T_S).ln();
        if span <= 0.0 {
            return 1.0;
        }
        ((t_s.max(ENV_MIN_T_S) / ENV_MIN_T_S).ln() / span).clamp(0.0, 1.0)
    }
}

fn adsr_params(spec: &AdsrSpec) -> AdsrParams {
    AdsrParams {
        attack_s: spec.attack_s,
        decay_s: spec.decay_s,
        sustain: spec.sustain,
        release_s: spec.release_s,
    }
}

/// The envelope of one note on `axis`, marks at
/// the start of the hold and of the release.
fn env_curve(spec: &AdsrSpec, axis: TimeAxis) -> Curve {
    let mut points = vec![0.0; CURVE_POINTS];
    let info = adsr::shape_to(adsr_params(spec), ENV_HOLD_S, axis.end_s, &mut points);
    Curve {
        points,
        marks: vec![axis.x(info.hold_start_s), axis.x(info.release_start_s)],
    }
}

/// The amp and filter envelopes on one shared time axis, which ends with the
/// longer of the two, so a column is the same time on both curves.
pub(crate) fn env_curves(amp: &AdsrSpec, filter: &AdsrSpec) -> (Curve, Curve) {
    let total = |spec| adsr::shape(adsr_params(spec), ENV_HOLD_S, &mut []).total_s;
    let axis = TimeAxis {
        end_s: total(amp).max(total(filter)),
    };
    (env_curve(amp, axis), env_curve(filter, axis))
}

fn dsp_mode(mode: FilterMode) -> svf::FilterMode {
    match mode {
        FilterMode::LowPass => svf::FilterMode::LowPass,
        FilterMode::HighPass => svf::FilterMode::HighPass,
        FilterMode::BandPass => svf::FilterMode::BandPass,
        FilterMode::Notch => svf::FilterMode::Notch,
    }
}

/// The filter magnitude over frequency, the cutoff marked.
fn filter_curve(patch: &PatchSpec, sample_rate: u32) -> Curve {
    let sr = sample_rate as f32;
    let query = MagnitudeQuery {
        mode: dsp_mode(patch.filter.mode),
        cutoff_hz: patch.filter.cutoff_hz,
        resonance: patch.filter.resonance,
        freq_hz: 0.0,
        sample_rate: sr,
    };
    let mut points = vec![0.0; CURVE_POINTS];
    svf::response_db(query, &mut points);
    let (low, high) = FILTER_DB_RANGE;
    for p in &mut points {
        *p = ((*p - low) / (high - low)).clamp(0.0, 1.0);
    }
    let top = FILTER_MAX_HZ
        .min(svf::MAX_CUTOFF_RATIO * sr)
        .max(FILTER_MIN_HZ * 2.0);
    let mark = (patch.filter.cutoff_hz.max(FILTER_MIN_HZ) / FILTER_MIN_HZ).ln()
        / (top / FILTER_MIN_HZ).ln();
    Curve {
        points,
        marks: vec![if mark.is_finite() {
            mark.clamp(0.0, 1.0)
        } else {
            0.0
        }],
    }
}

/// The naive (not band-limited) shape at `phase` (0..1), -1..=1.
fn naive_wave(osc: &OscSpec, phase: f32) -> f32 {
    match osc.wave {
        Wave::Sine => (std::f32::consts::TAU * phase).sin(),
        Wave::Triangle if phase < 0.5 => 4.0 * phase - 1.0,
        Wave::Triangle => 3.0 - 4.0 * phase,
        Wave::Saw => 2.0 * phase - 1.0,
        Wave::Square if phase < osc.pulse_width => 1.0,
        Wave::Square => -1.0,
    }
}

/// One cycle of oscillator `osc` (the first if it is missing).
fn wave_curve(patch: &PatchSpec, osc: Option<u8>) -> Curve {
    let Some(osc) = osc
        .and_then(|i| patch.oscs.get(usize::from(i)))
        .or_else(|| patch.oscs.first())
    else {
        return Curve::default();
    };
    let last = (WAVE_POINTS - 1) as f32;
    Curve {
        points: (0..WAVE_POINTS)
            .map(|i| (naive_wave(osc, i as f32 / last) + 1.0) / 2.0)
            .collect(),
        marks: Vec::new(),
    }
}

impl App {
    /// The Instrument screen: the edited track's patch.
    pub(crate) fn instrument_view(&self) -> InstrumentView {
        let ui = &self.ui.instrument;
        let track_name = self.edited_track().map(|t| t.name.clone());
        let Some(patch) = self.edited_patch_spec() else {
            return InstrumentView {
                patch_name: String::new(),
                track_name: track_name.unwrap_or_default(),
                rows: Vec::new(),
                selected: 0,
                entry: None,
                audition: None,
                gate_ms: self.gate_ms,
                env_amp: Curve::default(),
                env_filter: Curve::default(),
                filter: Curve::default(),
                wave: Curve::default(),
                shared_by_tracks: 0,
            };
        };
        let (rows, selected) = param_rows(patch, ui.row);
        let current = rows_for(patch).nth(ui.row);
        let entry = ui
            .entry
            .as_ref()
            .zip(current)
            .map(|(text, row)| format!("{}{text}", prompt(row)));
        let (env_amp, env_filter) = env_curves(&patch.amp_env, &patch.filter_env);
        InstrumentView {
            patch_name: patch.name.clone(),
            track_name: track_name.unwrap_or_default(),
            rows,
            selected,
            entry,
            audition: self.sounding_audition(),
            gate_ms: self.gate_ms,
            env_amp,
            env_filter,
            filter: filter_curve(patch, self.engine_rate().unwrap_or(DISPLAY_SAMPLE_RATE)),
            wave: wave_curve(patch, current.and_then(|r| r.osc)),
            shared_by_tracks: self.tracks_using(patch.id),
        }
    }

    /// The pitch auditioned on the edited track and not yet released.
    fn sounding_audition(&self) -> Option<u8> {
        let slot = self.edited_track()?.slot.0;
        // The newest one: a second pitch may still overlap the first.
        self.auditions
            .iter()
            .rev()
            .find(|a| a.track == slot)
            .map(|a| a.pitch)
    }

    /// How many tracks play `patch`.
    fn tracks_using(&self, patch: project::ids::PatchId) -> usize {
        self.project
            .tracks
            .iter()
            .filter(|t| t.instrument == project::model::InstrumentRef::Synth(patch))
            .count()
    }
}
