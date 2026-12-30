//! The Instrument screen's view (PLAN.md 6.4): the parameter rows with their
//! values, the curves, and the unit conversions between what the table
//! stores (`ids::synth` units) and what the screen shows and accepts.
//!
//! Display units are fixed per row, never switched by magnitude: Hz, ms (all
//! times), dB, semitones, cents, octaves. The curves are in model units; the
//! frontend draws them.

use dsp::adsr::{self, AdsrParams, ShapeSpan};
use dsp::svf::{self, MagnitudeQuery};
use project::ids::synth as ids;
use project::patch::{
    AdsrSpec, FilterMode, LfoSync, ModDest, ModSource, OscSpec, PatchSpec, SoundModel, Wave,
};
use project::patch_param::{
    PatchParamDesc, PatchParamId, Section as ParamSection, acts_on, rows_for,
};

use crate::app::App;
use crate::auto_marks::AutoMark;
use crate::param_list::{self, EntryTarget, ParamRow, fill, format_value, is_default};
use crate::view::{Curve, InstPage, InstrumentView, ParamRowView};

/// Sample rate of the filter curve while no engine runs. Display-only
/// preview; never used for audio.
const DISPLAY_SAMPLE_RATE: u32 = 48_000;
/// How finely the curves are drawn.
#[derive(Debug, Clone, Copy)]
struct Detail {
    /// Points of an envelope and of the filter curve.
    curve: usize,
    /// Points of the one-cycle waveform preview.
    wave: usize,
    /// Between the steps of an envelope there is a line, not a jump.
    smooth: bool,
}

/// For the dots of a terminal.
const DOTS: Detail = Detail {
    curve: 120,
    wave: 64,
    smooth: false,
};
/// For the points of a window.
const LINES: Detail = Detail {
    curve: 480,
    wave: 960,
    smooth: true,
};
/// How long the envelope preview holds the sustain before the note-off.
const ENV_HOLD_S: f32 = 0.5;
/// The filter curve spans these levels (dB) from the bottom to the top.
const FILTER_DB_RANGE: (f32, f32) = (-36.0, 18.0);
/// The filter curve spans 20 Hz to this, or 0.49 of the sample rate if lower.
const FILTER_MIN_HZ: f32 = 20.0;
const FILTER_MAX_HZ: f32 = 20_000.0;
/// First time of the envelope axis (see `dsp::adsr::shape`).
const ENV_MIN_T_S: f32 = 0.001;

/// The name of a section as its header shows it. A string has no oscillator:
/// only the noise rows are left under that header.
fn section_label(section: ParamSection, model: SoundModel) -> &'static str {
    match section {
        ParamSection::Global => "GLOBAL",
        ParamSection::String => "STRING",
        ParamSection::Osc if model == SoundModel::String => "NOISE",
        ParamSection::Osc => "OSC",
        ParamSection::Filter => "FILTER",
        ParamSection::Env => "ENV",
        ParamSection::Lfo => "LFO",
        ParamSection::Lfo2 => "LFO 2",
        ParamSection::Mod => "MOD",
        ParamSection::Matrix => "MATRIX",
    }
}

/// The name of a string row where no section header is above it. Some row names
/// would not say what they mean there, others would not fit a lane's header.
fn string_label(name: &'static str) -> &'static str {
    match name {
        "Decay" => "String decay",
        "Pickup position" => "Pickup pos",
        "Uneven picking" => "Uneven pick",
        "Ringing strings" => "Ringing",
        _ => name,
    }
}

/// The name of a row where no section header is above it: oscillator rows
/// start with `Osc N`, those of the second LFO with `LFO 2`.
pub(crate) fn row_label(row: &PatchParamDesc) -> String {
    match row.osc {
        Some(i) => format!("Osc {} {}", i + 1, row.name),
        None if row.section == ParamSection::Lfo2 => {
            format!("LFO 2 {}", row.name.to_lowercase())
        }
        None if row.section == ParamSection::String => string_label(row.name).to_owned(),
        None => row.name.to_owned(),
    }
}

/// The name of a row in the list, under its section's header.
fn list_label(row: &PatchParamDesc) -> String {
    if matches!(row.section, ParamSection::Lfo2 | ParamSection::String) {
        row.name.to_owned()
    } else {
        row_label(row)
    }
}

/// The typed-entry prompt of a patch row, e.g. `Cutoff (Hz)> `.
pub(crate) fn prompt(row: &PatchParamDesc) -> String {
    param_list::prompt(&row_label(row), &ParamRow::from_patch(row))
}

/// The parameters offered for `patch`. On a drum pad the voice settings are
/// left out, and so are the ringing strings: they do nothing there. A sound
/// offers what acts on its model.
pub(crate) fn shown_rows(
    patch: &PatchSpec,
    pad: bool,
) -> impl Iterator<Item = &'static PatchParamDesc> {
    const NOT_ON_PADS: [u16; 4] = [ids::VOICES, ids::LEGATO, ids::GLIDE_S, ids::STRING_RING];
    let model = patch.model;
    rows_for(patch).filter(move |d| acts_on(model, d.id) && !(pad && NOT_ON_PADS.contains(&d.id.0)))
}

/// The envelope, filter and wave plots of the Sound page.
#[derive(Default)]
struct Plots {
    env_amp: Curve,
    env_filter: Curve,
    env_mod: Curve,
    filter: Curve,
    wave: Curve,
}

/// The plots of `patch` with parameter `current` selected. They draw what a
/// synth sound is made of, so a cymbal has none, and a string has no wave.
fn plots(
    patch: &PatchSpec,
    current: Option<&PatchParamDesc>,
    (sample_rate, detail): (u32, Detail),
) -> Plots {
    if patch.model.is_cymbal() {
        return Plots::default();
    }
    let mod_env = shows_mod_env(patch, current.map(|r| r.id)).then_some(&patch.mod_env);
    let (env_amp, env_filter, env_mod) =
        detailed_env_curves([&patch.amp_env, &patch.filter_env], mod_env, detail);
    Plots {
        env_amp,
        env_filter,
        env_mod,
        filter: filter_curve(patch, sample_rate, detail.curve),
        wave: match patch.model {
            SoundModel::String => Curve::default(),
            _ => wave_curve(patch, current.and_then(|r| r.osc), detail.wave),
        },
    }
}

/// The parameters of the Sound page's list: the mod slots are not in it.
pub(crate) fn sound_rows(
    patch: &PatchSpec,
    pad: bool,
) -> impl Iterator<Item = &'static PatchParamDesc> {
    shown_rows(patch, pad).filter(|d| d.section != ParamSection::Matrix)
}

/// How many list rows (headers included) `params` of the patch make, and the
/// position of parameter `selected` among them.
pub(crate) fn list_shape(
    params: impl Iterator<Item = &'static PatchParamDesc>,
    patch: &PatchSpec,
    selected: usize,
) -> (usize, usize) {
    let (rows, at) = param_rows(params, patch, (selected, &|_| None));
    (rows.len(), at)
}

/// What a row shows as its value. A synced LFO takes its rate from the tempo,
/// so the number on its Rate row would not be heard.
fn value_text(patch: &PatchSpec, id: PatchParamId, row: &ParamRow, stored: f32) -> String {
    let synced = match id.0 {
        ids::LFO_RATE_HZ => patch.lfo.sync != LfoSync::Off,
        ids::LFO2_RATE_HZ => patch.lfo2.sync != LfoSync::Off,
        _ => false,
    };
    if synced {
        "synced".to_owned()
    } else {
        format_value(row, stored)
    }
}

/// The list: a header at the start of each section, then its parameters.
/// Returns the rows and the index in them of parameter `selected`; `mark`
/// tells which are automated.
fn param_rows(
    params: impl Iterator<Item = &'static PatchParamDesc>,
    patch: &PatchSpec,
    (selected, mark): (usize, &dyn Fn(PatchParamId) -> Option<AutoMark>),
) -> (Vec<ParamRowView>, usize) {
    let mut rows: Vec<ParamRowView> = Vec::new();
    let mut at = 0;
    let mut section = None;
    for (i, row) in params.enumerate() {
        if section != Some(row.section) {
            section = Some(row.section);
            rows.push(ParamRowView {
                section: row.section,
                label: section_label(row.section, patch.model).to_owned(),
                value_text: String::new(),
                fill: 0.0,
                is_default: true,
                header: true,
                mark: None,
            });
        }
        let stored = patch.get_param(row.id).unwrap_or(row.default);
        let shown = ParamRow::from_patch(row);
        if i == selected {
            at = rows.len();
        }
        rows.push(ParamRowView {
            section: row.section,
            label: list_label(row),
            value_text: value_text(patch, row.id, &shown, stored),
            fill: fill(&shown, stored),
            is_default: is_default(&shown, stored),
            header: false,
            mark: mark(row.id),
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
fn env_curve(spec: &AdsrSpec, axis: TimeAxis, detail: Detail) -> Curve {
    let mut points = vec![0.0; detail.curve];
    let params = adsr_params(spec);
    let info = if detail.smooth {
        let span = ShapeSpan {
            hold_s: ENV_HOLD_S,
            axis_end_s: axis.end_s,
        };
        adsr::shape_smooth_to(params, span, &mut points)
    } else {
        adsr::shape_to(params, ENV_HOLD_S, axis.end_s, &mut points)
    };
    Curve {
        points,
        marks: vec![axis.x(info.hold_start_s), axis.x(info.release_start_s)],
    }
}

/// Whether the mod envelope is worth a curve: a mod slot reads it, or one of
/// its rows is selected.
fn shows_mod_env(patch: &PatchSpec, selected: Option<PatchParamId>) -> bool {
    let read = patch.mods.0.iter().any(|slot| {
        slot.from != ModSource::Off
            && slot.to != ModDest::Off
            && [slot.from, slot.via].contains(&ModSource::ModEnv)
    });
    read || selected.is_some_and(|id| (ids::MOD_ATTACK_S..=ids::MOD_RELEASE_S).contains(&id.0))
}

/// The amp, filter and mod envelopes on one shared time axis, which ends with
/// the longest of those drawn, so a column is the same time on every curve.
/// Without a mod envelope its curve is empty.
fn detailed_env_curves(
    [amp, filter]: [&AdsrSpec; 2],
    mod_env: Option<&AdsrSpec>,
    detail: Detail,
) -> (Curve, Curve, Curve) {
    let total = |spec| adsr::shape(adsr_params(spec), ENV_HOLD_S, &mut []).total_s;
    let axis = TimeAxis {
        end_s: total(amp)
            .max(total(filter))
            .max(mod_env.map_or(0.0, total)),
    };
    (
        env_curve(amp, axis, detail),
        env_curve(filter, axis, detail),
        mod_env.map_or_else(Curve::default, |spec| env_curve(spec, axis, detail)),
    )
}

/// The envelopes as a terminal shows them.
#[cfg(test)]
pub(crate) fn env_curves(
    amp: &AdsrSpec,
    filter: &AdsrSpec,
    mod_env: Option<&AdsrSpec>,
) -> (Curve, Curve, Curve) {
    detailed_env_curves([amp, filter], mod_env, DOTS)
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
fn filter_curve(patch: &PatchSpec, sample_rate: u32, points: usize) -> Curve {
    let sr = sample_rate as f32;
    let query = MagnitudeQuery {
        mode: dsp_mode(patch.filter.mode),
        cutoff_hz: patch.filter.cutoff_hz,
        resonance: patch.filter.resonance,
        freq_hz: 0.0,
        sample_rate: sr,
    };
    let mut points = vec![0.0; points];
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
fn wave_curve(patch: &PatchSpec, osc: Option<u8>, points: usize) -> Curve {
    let Some(osc) = osc
        .and_then(|i| patch.oscs.get(usize::from(i)))
        .or_else(|| patch.oscs.first())
    else {
        return Curve::default();
    };
    let last = (points - 1) as f32;
    Curve {
        points: (0..points)
            .map(|i| (naive_wave(osc, i as f32 / last) + 1.0) / 2.0)
            .collect(),
        marks: Vec::new(),
    }
}

impl App {
    fn plots(&self, patch: &PatchSpec, current: Option<&PatchParamDesc>) -> Plots {
        let sample_rate = self.engine_rate().unwrap_or(DISPLAY_SAMPLE_RATE);
        let detail = if self.ui.in_window { LINES } else { DOTS };
        plots(patch, current, (sample_rate, detail))
    }

    /// The Instrument screen: the edited track's patch.
    pub(crate) fn instrument_view(&self) -> InstrumentView {
        let ui = &self.ui.instrument;
        let track_name = self.edited_track().map(|t| t.name.clone());
        let Some(patch) = self.edited_patch_spec() else {
            return InstrumentView {
                page: ui.page,
                matrix: None,
                patch_name: String::new(),
                track_name: track_name.unwrap_or_default(),
                rows: Vec::new(),
                selected: 0,
                first: 0,
                entry: None,
                audition: None,
                gate_ms: self.gate_ms,
                env_amp: Curve::default(),
                env_filter: Curve::default(),
                env_mod: Curve::default(),
                filter: Curve::default(),
                wave: Curve::default(),
                shared_by_tracks: 0,
                pad: None,
                marks: Vec::new(),
                channel_changed: false,
                channel: None,
                editor: None,
            };
        };
        let mark = |id| self.sound_mark(id);
        let (rows, selected) = param_rows(self.edited_rows(), patch, (ui.row, &mark));
        let current = self.cursor_desc();
        let entry = self
            .ui
            .entry
            .as_ref()
            .filter(|e| e.target == EntryTarget::PatchParam)
            .zip(current)
            .map(|(e, row)| format!("{}{}", prompt(row), e.text));
        let plots = self.plots(patch, current);
        let channel = self.channel_patch().map(|id| self.channel_view(id));
        // The other pages replace the parameter list.
        let (rows, selected, first) = match ui.page {
            InstPage::Sound => (rows, selected, ui.first),
            InstPage::Mod | InstPage::Channel => (Vec::new(), 0, 0),
        };
        InstrumentView {
            page: ui.page,
            matrix: (ui.page == InstPage::Mod).then(|| self.matrix_view(patch)),
            patch_name: patch.name.clone(),
            track_name: track_name.unwrap_or_default(),
            rows,
            selected,
            first,
            entry: entry.or_else(|| self.channel_entry_text()),
            audition: self.sounding_audition(),
            gate_ms: self.gate_ms,
            env_amp: plots.env_amp,
            env_filter: plots.env_filter,
            env_mod: plots.env_mod,
            filter: plots.filter,
            wave: plots.wave,
            shared_by_tracks: self.tracks_using(patch.id),
            pad: self.pad_header(),
            marks: self.channel_marks(patch.id),
            channel_changed: self.project.channels.contains_key(&patch.id),
            editor: channel.as_ref().and_then(|_| self.insert_editor_view()),
            channel,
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

    /// How many tracks play `patch`, as their synth's or on a drum pad.
    fn tracks_using(&self, patch: project::ids::PatchId) -> usize {
        self.project
            .tracks
            .iter()
            .filter(|t| {
                let played = self.project.played_patches(t.instrument);
                played.iter().any(|&(_, id)| id == patch)
            })
            .count()
    }
}
