//! Frontend-independent application logic shared by the TUI and the later GUI.
//!
//! A frontend translates native input into a [`KeyChord`] and calls
//! [`App::dispatch_key`], calls [`App::tick`] once per frame, and draws from
//! [`App::view`]. This crate never imports ratatui, crossterm or egui
//! (PLAN.md 6.1).

mod action;
mod action_mixer;
mod app;
mod arr_clips;
mod arr_state;
mod arr_transport;
mod arrangement;
mod audio_backend;
mod audio_supervisor;
mod auto_edit;
mod auto_follow;
mod auto_make;
mod auto_marks;
mod auto_names;
mod auto_panel;
mod auto_state;
mod auto_value;
mod auto_view;
mod autosave;
mod chain;
mod channel_page;
mod channel_view;
mod coalesce;
mod command_line;
mod commands;
mod drag;
mod drum_roll;
mod edits;
mod export;
mod fader;
mod file_ops;
mod geom;
mod geom_arr;
mod geom_auto;
mod geom_inst;
mod geom_matrix;
mod geom_picker;
mod geom_roll;
mod grid;
mod help;
mod hints;
mod hit;
mod hit_arr;
mod hit_auto;
mod hit_inst;
mod hit_matrix;
mod hit_mixer;
mod hit_roll;
mod insert;
mod instrument;
mod instrument_view;
mod key;
mod key_scopes;
mod keymap;
mod kit_ops;
mod lane_hold;
mod matrix_page;
mod matrix_view;
mod meter_ballistics;
mod meter_state;
mod midi;
mod midi_router;
mod mixer_detail;
mod mixer_edit;
mod mixer_editor_view;
mod mixer_inserts;
mod mixer_layout;
mod mixer_pan;
mod mixer_sends;
mod mixer_ui;
mod mixer_view;
mod names;
mod outbox;
mod own_file;
mod param_list;
mod param_off;
mod piano;
mod piano_roll;
mod pointer;
mod pointer_arr;
mod pointer_auto;
mod pointer_inst;
mod pointer_mixer;
mod pointer_picker;
mod pointer_roll;
mod preset_load;
mod preset_pick;
mod preset_store;
mod prompt;
mod quantize;
mod question;
mod quit;
mod record;
mod record_settings;
mod recover;
pub mod roll_math;
mod roll_select;
mod roll_state;
mod row_map;
mod snap;
mod snapshot;
mod song;
mod spot;
mod take;
mod take_place;
mod track_ops;
mod translate;
mod translate_channel;
mod ui_model;
mod view;
mod view_arr;
mod view_roll;
mod wheel;
mod window;

#[cfg(test)]
mod tests;

pub use action::{Action, UnknownAction};
pub use app::{App, FADER_MAX_DB, FADER_MIN_DB};
pub use arr_state::ArrUi;
pub use audio_backend::{AudioBackend, Fallback, OpenedAudio};
pub use audio_supervisor::{LossReason, RecoveryPolicy, Resume};
pub use auto_marks::AutoMark;
pub use auto_view::{AutoLaneView, AutoPointView, AutomationView, LINE_STEPS};
pub use autosave::AutosaveConfig;
pub use channel_page::ChannelRow;
pub use channel_view::{ChannelRowView, ChannelView};
pub use engine::StreamErrorCode;
pub use geom::{CellPos, CellRect};
pub use geom_arr::{ArrGeom, LaneCell, TRACK_ROWS};
pub use geom_auto::AutoGeom;
pub use geom_inst::{
    BAR_CELLS, CLOSE_MARK, EditorGeom, InstGeom, LABEL_CHARS, LAST_BAR_CELL, LIST_WIDTH,
    PAD_ARROWS, VALUE_CHARS, page_title, scroll_offset,
};
pub use geom_matrix::{AMOUNT_CHARS, MatrixGeom};
pub use geom_picker::{PickerGeom, PickerShape};
pub use geom_roll::{BORDER_COLS, CHROME_ROWS, KEY_WIDTH, LANE_ROWS, RollGeom};
pub use grid::{DEFAULT_PITCH, STEP_TICKS};
pub use help::HELP_GUTTER;
pub use hit::{ClipPart, LoopEnd, NotePart, RowPart, Target};
pub use hit_arr::{LoopMarkers, hit_arr, loop_marker_cols, loop_marker_units};
pub use hit_auto::hit_auto;
pub use hit_inst::hit_inst;
pub use hit_mixer::hit_mixer;
pub use hit_roll::hit_roll;
pub use key::{ChordError, Key, KeyChord, KeyInput, KeyPhase, Modifiers};
pub use keymap::{DEFAULT_KEYMAP_TOML, Keymap, KeymapError, Mode, Scope};
pub use midi::{MidiInputs, MidiStatus};
pub use midi_router::{LiveSink, MidiRouter};
pub use mixer_editor_view::InsertEditorView;
pub use mixer_layout::{
    EDITOR_WIDTH, FlagCells, MixerCell, MixerHit, MixerLayout, MixerRows, MixerSlot, RED_DB,
    SCALE_MAX_DB, SCALE_MIN_DB, STRIP_PITCH, STRIP_WIDTH, YELLOW_DB, fader_cap_row,
    fader_db_at_row, scale_eighths, scale_fill,
};
pub use mixer_pan::PanThumb;
pub use mixer_ui::Area;
pub use mixer_view::{InsertSlotView, MeterView, MixerView, SendView, StripKind, StripView};
pub use names::one_cell_name;
pub use outbox::{CommandSink, Outbox};
pub use pointer::{Button, MOUSE_HELP, Pointer, PointerKind, Wheel};
pub use preset_store::PresetConfig;
pub use project::ids::synth::ModField;
pub use project::patch_param::Section as ParamSection;
pub use recover::newest_recovery;
pub use roll_state::{ClipNote, MixerViewport, RollUi, Viewport};
pub use snap::{
    ARR_SNAPS, ARR_ZOOMS_TICKS_PER_COL, ArrSnap, DEFAULT_ARR_SNAP_INDEX, DEFAULT_ARR_ZOOM_INDEX,
    DEFAULT_ROLL_ZOOM_INDEX, DEFAULT_SNAP_INDEX, ROLL_ZOOMS_TICKS_PER_COL, SNAPS, SnapDiv,
};
pub use song::{INIT_PATCH_NAME, default_song, load_song};
pub use spot::{Spot, Within};
pub use view::{
    AudioView, Curve, HelpEntry, HelpGroup, HelpView, InstPage, InstrumentView, MatrixView,
    ModCell, ModSlotView, PadHeader, ParamRowView, PickerView, PromptView, QuestionView, Screen,
    TransportView, ViewSnapshot, bar_beat_tick,
};
pub use view_arr::{ArrangementView, ClipView, TrackRowView};
pub use view_roll::{
    CursorView, DrumGrid, LaneView, RollNote, RollRow, RollView, RulerKind, RulerMark,
    SelectionView,
};
pub use window::PointerShape;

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
mod note_name_tests {
    use super::note_name;

    #[test]
    fn note_names() {
        assert_eq!(note_name(69), "A4");
        assert_eq!(note_name(60), "C4");
        assert_eq!(note_name(61), "C#4");
        assert_eq!(note_name(21), "A0");
        assert_eq!(note_name(0), "C-1");
    }
}
