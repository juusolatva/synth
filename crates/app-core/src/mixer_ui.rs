//! The Mixer screen's UI-only state (never saved) and its navigation: the
//! cursor strip, the focused area, the selected insert and send, and the
//! scrolling windows (M12 2.7).

use project::ids::StripId;
use project::model::{InsertModel, SendModel};
use project::routing::{MASTER_INDEX, RETURN_BASE, TRACK_BASE};

use crate::app::App;
use crate::view::Screen;

/// The part of a strip that has the keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Area {
    /// Fader, pan, trim and the flags.
    #[default]
    Level,
    Inserts,
    /// Tracks only.
    Sends,
}

impl Area {
    const CYCLE: [Self; 3] = [Self::Level, Self::Inserts, Self::Sends];
}

/// The open insert editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct InsertEditor {
    pub strip: StripId,
    pub index: u8,
    /// The selected parameter row.
    pub row: usize,
}

impl InsertEditor {
    /// Whether the editor still has an insert to edit on the cursor strip.
    fn is_open_on(&self, cursor: StripId, inserts: usize) -> bool {
        self.strip == cursor && usize::from(self.index) < inserts
    }
}

/// The Mixer screen's cursor and windows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MixerUi {
    /// Track, return or master.
    pub cursor: StripId,
    /// Where the cursor was in the strip order, to repair it when its strip
    /// vanishes.
    pub cursor_index: usize,
    pub area: Area,
    /// The selected insert and the first visible insert row.
    pub insert: u8,
    pub insert_first: u8,
    /// The selected send and the first visible send row.
    pub send: u8,
    pub send_first: u8,
    /// The first visible scrolling strip (tracks, then returns).
    pub first: usize,
    pub editor: Option<InsertEditor>,
}

impl Default for MixerUi {
    fn default() -> Self {
        Self {
            cursor: StripId::Master,
            cursor_index: 0,
            area: Area::Level,
            insert: 0,
            insert_first: 0,
            send: 0,
            send_first: 0,
            first: 0,
            editor: None,
        }
    }
}

/// The first row of a window of `rows` rows over `len` items that keeps
/// `selected` visible, moving `first` as little as possible.
pub(crate) fn scrolled(first: usize, selected: usize, rows: usize, len: usize) -> usize {
    let rows = rows.max(1);
    let first = if selected < first {
        selected
    } else if selected >= first + rows {
        selected + 1 - rows
    } else {
        first
    };
    first.min(len.saturating_sub(rows))
}

impl App {
    /// Every strip in cursor order: tracks, then returns, then the master.
    pub(crate) fn mixer_strip_ids(&self) -> Vec<StripId> {
        let tracks = self.project.tracks.iter().map(|t| StripId::Track(t.id));
        let returns = self
            .project
            .mixer
            .returns
            .iter()
            .map(|r| StripId::Return(r.id));
        tracks.chain(returns).chain([StripId::Master]).collect()
    }

    /// Where the strip's meter lives in the routing table's order.
    pub(crate) fn strip_index(&self, id: StripId) -> Option<usize> {
        match id {
            StripId::Track(t) => {
                let t = self.project.tracks.iter().find(|x| x.id == t)?;
                Some(TRACK_BASE + usize::from(t.slot.0))
            }
            StripId::Return(r) => {
                let r = self.project.mixer.returns.iter().find(|x| x.id == r)?;
                Some(RETURN_BASE + usize::from(r.slot.0))
            }
            StripId::Master => Some(MASTER_INDEX),
            // Channels have no meter.
            StripId::Channel(_) => None,
        }
    }

    /// The inserts of any strip.
    pub(crate) fn strip_inserts(&self, id: StripId) -> &[InsertModel] {
        match id {
            StripId::Master => &self.project.mixer.master.inserts,
            _ => self.strip_model(id).map_or(&[], |s| &s.inserts),
        }
    }

    /// The sends of a track or channel (returns and the master have none).
    pub(crate) fn strip_sends(&self, id: StripId) -> &[SendModel] {
        match id {
            StripId::Track(_) | StripId::Channel(_) => {
                self.strip_model(id).map_or(&[], |s| &s.sends)
            }
            StripId::Return(_) | StripId::Master => &[],
        }
    }

    /// The number of inserts on a strip.
    pub(crate) fn insert_count(&self, id: StripId) -> usize {
        self.strip_inserts(id).len()
    }

    /// The number of sends of a strip.
    pub(crate) fn send_count(&self, id: StripId) -> usize {
        self.strip_sends(id).len()
    }

    /// Whether the strip has the area (returns and the master lack Sends).
    pub(crate) fn strip_has_area(id: StripId, area: Area) -> bool {
        area != Area::Sends || matches!(id, StripId::Track(_))
    }

    /// Puts the cursor on `id` and keeps it in view; a new strip starts at
    /// the first insert and send. The edited track follows a track strip.
    pub(crate) fn mixer_set_cursor(&mut self, id: StripId) {
        let index = self
            .mixer_strip_ids()
            .iter()
            .position(|s| *s == id)
            .unwrap_or(0);
        let ui = &mut self.ui.mixer;
        if ui.cursor != id {
            ui.insert = 0;
            ui.insert_first = 0;
            ui.send = 0;
            ui.send_first = 0;
        }
        ui.cursor = id;
        ui.cursor_index = index;
        if !Self::strip_has_area(id, ui.area) {
            ui.area = Area::Level;
        }
        self.revalidate_mixer();
        self.sync_track_to_row();
    }

    /// Called when the Mixer is shown: the cursor starts on the edited track.
    pub(crate) fn mixer_enter_screen(&mut self) {
        let start = self
            .edited_track()
            .map(|t| StripId::Track(t.id))
            .or_else(|| self.mixer_strip_ids().first().copied())
            .unwrap_or(StripId::Master);
        self.ui.mixer.area = Area::Level;
        self.ui.mixer.editor = None;
        self.mixer_set_cursor(start);
    }

    /// `h` / `l`: the cursor `delta` strips on, stopping at both ends. The
    /// area falls back to Level when the new strip lacks it.
    pub(crate) fn mixer_step_strip(&mut self, delta: isize) {
        let ids = self.mixer_strip_ids();
        let at = ids
            .iter()
            .position(|s| *s == self.ui.mixer.cursor)
            .unwrap_or(0);
        let to = at.saturating_add_signed(delta).min(ids.len() - 1);
        self.mixer_set_cursor(ids[to]);
    }

    /// The semantic selection the keys use and the mouse too.
    pub(crate) fn mixer_select(&mut self, strip: StripId, area: Area) {
        self.mixer_set_cursor(strip);
        if Self::strip_has_area(strip, area) {
            self.ui.mixer.area = area;
        }
        self.ui.mixer.editor = None;
    }

    /// `J` / `K`: the next area in the order Level, Inserts, Sends, skipping
    /// the ones the strip lacks.
    pub(crate) fn mixer_step_area(&mut self, dir: isize) {
        let cursor = self.ui.mixer.cursor;
        let at = Area::CYCLE
            .iter()
            .position(|a| *a == self.ui.mixer.area)
            .unwrap_or(0);
        let len = Area::CYCLE.len() as isize;
        let next = (1..=len)
            .map(|n| Area::CYCLE[(at as isize + n * dir).rem_euclid(len) as usize])
            .find(|a| Self::strip_has_area(cursor, *a));
        self.ui.mixer.area = next.unwrap_or(Area::Level);
        self.ui.mixer.editor = None;
    }

    /// `j` / `k` in Inserts: the selected insert `delta` rows on.
    pub(crate) fn mixer_select_insert(&mut self, delta: isize) {
        let len = self.insert_count(self.ui.mixer.cursor);
        let at = usize::from(self.ui.mixer.insert);
        let to = at.saturating_add_signed(delta).min(len.saturating_sub(1));
        self.ui.mixer.insert = u8::try_from(to).unwrap_or(u8::MAX);
        self.revalidate_mixer();
    }

    /// `j` / `k` in Sends: the selected send `delta` rows on.
    pub(crate) fn mixer_select_send(&mut self, delta: isize) {
        let len = self.send_count(self.ui.mixer.cursor);
        let at = usize::from(self.ui.mixer.send);
        let to = at.saturating_add_signed(delta).min(len.saturating_sub(1));
        self.ui.mixer.send = u8::try_from(to).unwrap_or(u8::MAX);
        self.revalidate_mixer();
    }

    /// Repairs the cursor, area, selections, windows and editor after the
    /// project or the viewport changed.
    pub(crate) fn revalidate_mixer(&mut self) {
        let ids = self.mixer_strip_ids();
        let cursor = self.ui.mixer.cursor;
        let at = match ids.iter().position(|s| *s == cursor) {
            Some(at) => at,
            None => self.ui.mixer.cursor_index.min(ids.len() - 1),
        };
        let repaired = ids[at] != cursor;
        let cursor = ids[at];
        let view = self.ui.viewport.mixer;
        let strips = usize::from(view.visible_strips(self.ui.mixer.editor.is_some()));
        let inserts = self.insert_count(cursor);
        let sends = self.send_count(cursor);
        let frozen = self.scroll_frozen();
        let ui = &mut self.ui.mixer;
        ui.cursor = cursor;
        ui.cursor_index = at;
        if repaired {
            // A different strip: its selection and windows start afresh,
            // as after an explicit move.
            (ui.insert, ui.insert_first, ui.send, ui.send_first) = (0, 0, 0, 0);
        }
        if !Self::strip_has_area(cursor, ui.area) {
            ui.area = Area::Level;
        }
        let clamp = |sel: u8, len: usize| u8::try_from(usize::from(sel).min(len.saturating_sub(1)));
        ui.insert = clamp(ui.insert, inserts).unwrap_or(0);
        ui.send = clamp(ui.send, sends).unwrap_or(0);
        let window = |first: u8, sel: u8, rows: u8, len: usize| {
            let first = scrolled(usize::from(first), usize::from(sel), usize::from(rows), len);
            u8::try_from(first).unwrap_or(0)
        };
        ui.insert_first = window(ui.insert_first, ui.insert, view.insert_rows, inserts);
        ui.send_first = window(ui.send_first, ui.send, view.send_rows, sends);
        // The master is pinned: only the scrolling strips have a window.
        let scrolling = ids.len() - 1;
        // A wheel scroll or an open drag keeps the window where it is.
        ui.first = if at < scrolling && !frozen {
            scrolled(ui.first, at, strips, scrolling)
        } else {
            ui.first.min(scrolling.saturating_sub(strips))
        };
        ui.editor = ui.editor.filter(|e| e.is_open_on(cursor, inserts));
    }

    /// `:trackname` and `:deltrack` act on the strip in view: on the Mixer a
    /// return or the master is refused, never a stale track.
    /// Returns whether it refused (and said so in the status line).
    pub(crate) fn refuses_track_command(&mut self) -> bool {
        let off_track = !matches!(self.ui.mixer.cursor, StripId::Track(_));
        let refused = self.ui.screen == Screen::Mixer && off_track;
        if refused {
            self.set_status("select a track strip");
        }
        refused
    }
}
