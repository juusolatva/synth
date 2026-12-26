//! The Mixer screen's view model (M12 2.8). Everything is precomputed here:
//! the frontend does no dB math and draws strictly from [`MixerLayout`].

use project::automation::{LaneTarget, TrackParam};
use project::ids::StripId;
use project::model::{EffectKind, InsertModel, Output, SendModel, StripModel};

use crate::app::App;
use crate::auto_marks::{AutoMark, mark_of};
use crate::meter_state::StripMeter;
use crate::mixer_editor_view::InsertEditorView;
use crate::mixer_layout::{GR_FULL_DB, MixerLayout, RED_DB, YELLOW_DB, scale_eighths, scale_fill};
use crate::mixer_ui::Area;
use crate::roll_state::MixerViewport;

/// Fader levels at or below this are silent and shown as `-inf`.
const SILENT_DB: f32 = dsp::db::SILENCE_DB;
/// Palette indices of returns and the master (tracks carry their own).
const RETURN_COLOUR: u8 = 6;
const MASTER_COLOUR: u8 = 7;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StripKind {
    Track,
    Return,
    Master,
}

/// One strip.
#[derive(Debug, Clone, PartialEq)]
pub struct StripView {
    pub id: StripId,
    pub kind: StripKind,
    /// The short label: the track number, `R1`, `M`.
    pub label: String,
    pub name: String,
    /// The palette index; the frontend maps it to a colour.
    pub colour: u8,
    pub muted: bool,
    pub soloed: bool,
    /// Solo does nothing here: the master, a return or a key-only track.
    pub solo_disabled: bool,
    pub key_only: bool,
    pub selected: bool,
    /// -1 (left) to 1 (right); 0 on the master.
    pub pan: f32,
    /// `C`, `L30`, `R100`; empty on the master.
    pub pan_text: String,
    pub fader_db: f32,
    /// `-3.0`, or `-inf` at or below -90 dB.
    pub fader_text: String,
    /// Where the fader lies on the -60..+6 scale, 0..=1.
    pub fader_fill: f32,
    /// Where 0 dB lies on the same scale.
    pub zero_db_fill: f32,
    /// The fader is above 0 dB.
    pub fader_over: bool,
    /// The track automates its fader, its pan.
    pub fader_mark: Option<AutoMark>,
    pub pan_mark: Option<AutoMark>,
    pub meter: MeterView,
    /// The visible window of the inserts.
    pub inserts: Vec<InsertSlotView>,
    /// How many inserts are not in the window.
    pub insert_more: u8,
    /// The visible window of the sends (tracks only).
    pub sends: Vec<SendView>,
    pub send_more: u8,
    /// The area that has the keys (the cursor strip only).
    pub focus: Option<Area>,
}

/// A strip's meter in eighths of a cell, over `rows` cells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeterView {
    /// The rows of the bars (the meter block less its clip row).
    pub rows: u8,
    pub fill_eighths: [u16; 2],
    pub hold_eighth: [u16; 2],
    /// Eighth indices of -12 and -3 dB: a cell is green below the first,
    /// yellow below the second, red from there.
    pub yellow_from: u16,
    pub red_from: u16,
    /// The clip latch is set.
    pub clipped: bool,
    /// Gain reduction, filling the column from the top.
    pub gr_eighths: u16,
}

/// One insert slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InsertSlotView {
    /// `EQ`, `FL`, `CP`, `DL`, `RV` or `DR`.
    pub kind_label: &'static str,
    pub bypassed: bool,
    pub selected: bool,
    /// The name of the sidechain source track.
    pub key: Option<String>,
    /// The compressor plays its key instead of the signal.
    pub listen: bool,
}

/// One send slot.
#[derive(Debug, Clone, PartialEq)]
pub struct SendView {
    /// The return's name, 3 characters.
    pub name: String,
    /// 4 characters: `-inf`, ` -12`, `-6.0`.
    pub level_text: String,
    pub fill: f32,
    pub pre: bool,
    pub selected: bool,
    /// The track automates this send's level.
    pub mark: Option<AutoMark>,
}

/// The Mixer screen (built only while it is shown).
#[derive(Debug, Clone, PartialEq)]
pub struct MixerView {
    /// The visible scrolling strips, tracks then returns.
    pub strips: Vec<StripView>,
    /// The master, always shown.
    pub master: StripView,
    /// Index into the scrolling strips of the first visible one, and how
    /// many there are (for the `3-9 of 14` title).
    pub first: usize,
    pub total: usize,
    /// Index in `strips` of the first return, when a track is visible before it.
    pub divider_before: Option<usize>,
    pub area: Area,
    /// The line under the strips about the cursor strip.
    pub detail: String,
    /// The insert editor, while it is open.
    pub editor: Option<InsertEditorView>,
    pub layout: MixerLayout,
}

/// `(label, name)` of an insert kind: `("CP", "Compressor")`.
fn kind_names(kind: EffectKind) -> (&'static str, &'static str) {
    match kind {
        EffectKind::Eq => ("EQ", "EQ"),
        EffectKind::Filter => ("FL", "Filter"),
        EffectKind::Compressor => ("CP", "Compressor"),
        EffectKind::Delay => ("DL", "Delay"),
        EffectKind::Reverb => ("RV", "Reverb"),
        EffectKind::Drive => ("DR", "Drive"),
        EffectKind::Cabinet => ("CB", "Cabinet"),
        EffectKind::Chorus => ("CH", "Chorus"),
        EffectKind::Phaser => ("PH", "Phaser"),
        EffectKind::Tremolo => ("TR", "Tremolo"),
    }
}

/// The two-letter label of an insert kind.
#[must_use]
pub fn kind_label(kind: EffectKind) -> &'static str {
    kind_names(kind).0
}

/// The full name of an insert kind.
pub(crate) fn kind_name(kind: EffectKind) -> &'static str {
    kind_names(kind).1
}

/// `C`, `L30` or `R100`.
pub(crate) fn pan_text(pan: f32) -> String {
    let percent = (pan.abs() * 100.0).round() as u32;
    match (percent, pan < 0.0) {
        (0, _) => "C".to_owned(),
        (p, true) => format!("L{p}"),
        (p, false) => format!("R{p}"),
    }
}

/// A level for the strip's fader text: one decimal, `-inf` when silent.
pub(crate) fn level_text(db: f32) -> String {
    if db <= SILENT_DB {
        return "-inf".to_owned();
    }
    let text = format!("{db:.1}");
    if text == "-0.0" {
        "0.0".to_owned()
    } else {
        text
    }
}

fn meter_view(meter: &StripMeter, bar_rows: u8) -> MeterView {
    let eighths = |db: f32| scale_eighths(db, bar_rows);
    let full = u16::from(bar_rows) * 8;
    let gr = (meter.gr_db / GR_FULL_DB).clamp(0.0, 1.0) * f32::from(full);
    MeterView {
        rows: bar_rows,
        fill_eighths: meter.peak_db.map(eighths),
        hold_eighth: meter.hold.map(|h| eighths(h.peak_hold_db)),
        yellow_from: eighths(YELLOW_DB),
        red_from: eighths(RED_DB),
        clipped: meter.clip_latched,
        gr_eighths: gr.round() as u16,
    }
}

/// The window of `len` items of `rows` rows that starts at `first`.
fn window<T>(items: impl Iterator<Item = T>, first: u8, rows: u8) -> Vec<T> {
    items
        .skip(usize::from(first))
        .take(usize::from(rows))
        .collect()
}

/// What `StripView` needs from a strip's model.
struct StripFields<'a> {
    kind: StripKind,
    label: String,
    name: String,
    colour: u8,
    model: &'a StripModel,
}

impl App {
    /// The Mixer screen's view model.
    pub(crate) fn mixer_view(&self) -> MixerView {
        let viewport = self.ui.viewport.mixer;
        let editor_open = self.ui.mixer.editor.is_some();
        let shown = usize::from(viewport.visible_strips(editor_open));
        let ids = self.mixer_strip_ids();
        let scrolling = ids.len() - 1;
        let first = self.ui.mixer.first.min(scrolling);
        let strips: Vec<StripView> = ids[first..scrolling]
            .iter()
            .take(shown)
            .map(|id| self.strip_view(*id, &viewport))
            .collect();
        let first_return = strips.iter().position(|s| s.kind == StripKind::Return);
        let divider_before = first_return.filter(|i| *i > 0);
        MixerView {
            master: self.strip_view(StripId::Master, &viewport),
            first,
            total: scrolling,
            divider_before,
            area: self.ui.mixer.area,
            detail: self.mixer_detail(),
            editor: self.insert_editor_view(),
            layout: MixerLayout::new(&viewport, divider_before, editor_open),
            strips,
        }
    }

    fn strip_fields(&self, id: StripId) -> Option<StripFields<'_>> {
        match id {
            StripId::Track(t) => {
                let at = self.project.tracks.iter().position(|x| x.id == t)?;
                let track = &self.project.tracks[at];
                Some(StripFields {
                    kind: StripKind::Track,
                    label: (at + 1).to_string(),
                    name: track.name.clone(),
                    colour: track.color,
                    model: &track.strip,
                })
            }
            StripId::Return(r) => {
                let at = self.project.mixer.returns.iter().position(|x| x.id == r)?;
                let ret = &self.project.mixer.returns[at];
                Some(StripFields {
                    kind: StripKind::Return,
                    label: format!("R{}", at + 1),
                    name: ret.name.clone(),
                    colour: RETURN_COLOUR,
                    model: &ret.strip,
                })
            }
            // The Mixer screen shows no channels.
            StripId::Master | StripId::Channel(_) => None,
        }
    }

    fn strip_view(&self, id: StripId, viewport: &MixerViewport) -> StripView {
        let bar_rows = viewport.meter_rows.saturating_sub(1);
        let meter = self
            .strip_index(id)
            .map_or_else(StripMeter::default, |i| self.meters.slots[i]);
        let selected = self.ui.mixer.cursor == id;
        let fader_db = self.strip_fader_db(id);
        let fields = self.strip_fields(id);
        let (kind, label, name, colour) = match &fields {
            Some(f) => (f.kind, f.label.clone(), f.name.clone(), f.colour),
            None => (
                StripKind::Master,
                "M".to_owned(),
                "Master".to_owned(),
                MASTER_COLOUR,
            ),
        };
        let model = fields.as_ref().map(|f| f.model);
        let key_only = model.is_some_and(|m| m.output == Output::None);
        let pan = model.map_or(0.0, |m| m.pan);
        let mut view = StripView {
            id,
            kind,
            label,
            name,
            colour,
            muted: model.is_some_and(|m| m.mute),
            soloed: model.is_some_and(|m| m.solo),
            solo_disabled: kind != StripKind::Track || key_only,
            key_only,
            selected,
            pan,
            pan_text: if kind == StripKind::Master {
                String::new()
            } else {
                pan_text(pan)
            },
            fader_db,
            fader_text: level_text(fader_db),
            fader_fill: scale_fill(fader_db),
            zero_db_fill: scale_fill(0.0),
            fader_over: fader_db > 0.0,
            fader_mark: None,
            pan_mark: None,
            meter: meter_view(&meter, bar_rows),
            inserts: Vec::new(),
            insert_more: 0,
            sends: Vec::new(),
            send_more: 0,
            focus: selected.then_some(self.ui.mixer.area),
        };
        self.fill_slots(&mut view, viewport);
        self.mark_strip(&mut view);
        view
    }

    /// The windows of inserts and sends of a strip. Only the cursor strip
    /// scrolls and has a selection.
    fn fill_slots(&self, view: &mut StripView, viewport: &MixerViewport) {
        let ui = &self.ui.mixer;
        let cursor = view.selected;
        let (insert_first, send_first) = if cursor {
            (ui.insert_first, ui.send_first)
        } else {
            (0, 0)
        };
        let inserts = self.strip_inserts(view.id);
        let select = |area: Area, at: u8, index: usize| {
            cursor && ui.area == area && usize::from(at) == index
        };
        let slots = inserts
            .iter()
            .enumerate()
            .map(|(i, insert)| InsertSlotView {
                selected: select(Area::Inserts, ui.insert, i),
                ..self.insert_slot_view(insert)
            });
        view.inserts = window(slots, insert_first, viewport.insert_rows);
        view.insert_more = hidden(inserts.len(), view.inserts.len());
        let sends = self.strip_sends(view.id);
        let track = self.strip_track(view.id);
        let mark = |to| mark_of(track?, &LaneTarget::Track(TrackParam::Send(to)));
        let slots = sends.iter().enumerate().map(|(i, send)| SendView {
            selected: select(Area::Sends, ui.send, i),
            mark: mark(send.to),
            ..self.send_view(send)
        });
        view.sends = window(slots, send_first, viewport.send_rows);
        view.send_more = hidden(sends.len(), view.sends.len());
    }

    fn insert_slot_view(&self, insert: &InsertModel) -> InsertSlotView {
        let key = insert.sidechain.map(|s| {
            let source = self.project.tracks.iter().find(|t| t.id == s.track);
            source.map_or_else(|| "?".to_owned(), |t| t.name.clone())
        });
        InsertSlotView {
            kind_label: kind_label(insert.kind),
            bypassed: insert.bypass,
            selected: false,
            key,
            listen: insert.params.get(KEY_LISTEN).is_some_and(|v| *v >= 0.5),
        }
    }

    fn send_view(&self, send: &SendModel) -> SendView {
        let name = self
            .project
            .mixer
            .returns
            .iter()
            .find(|r| r.id == send.to)
            .map_or_else(|| "?".to_owned(), |r| r.name.chars().take(3).collect());
        SendView {
            mark: None,
            name,
            level_text: send_level_text(send.level_db),
            fill: scale_fill(send.level_db),
            pre: send.pre_fader,
            selected: false,
        }
    }
}

/// The compressor's key-listen parameter.
const KEY_LISTEN: &str = "key_listen";

/// How many of `len` items are outside a window showing `shown`.
fn hidden(len: usize, shown: usize) -> u8 {
    u8::try_from(len - shown).unwrap_or(u8::MAX)
}

/// A send level in 4 cells: `-inf`, ` -12`, `-6.0`.
fn send_level_text(db: f32) -> String {
    if db <= SILENT_DB {
        "-inf".to_owned()
    } else if db.abs() >= 9.95 {
        format!("{db:>4.0}")
    } else {
        format!("{db:>4.1}")
    }
}
