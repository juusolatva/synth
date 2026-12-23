//! Building the [`ViewSnapshot`].

use project::timing::{Tick, frame_of, tempo_segments};
use unicode_width::UnicodeWidthStr;

use crate::action::Action;
use crate::app::{App, AudioState};
use crate::key::KeyChord;
use crate::keymap::{Mode, Scope};
use crate::snap::SNAPS;
use crate::view::{
    AudioView, HelpEntry, HelpGroup, PickerView, Screen, TransportView, ViewSnapshot,
};
use crate::view_arr::ArrangementView;
use crate::view_roll::RollView;
use engine::StreamErrorCode;

impl App {
    /// Read-only data for drawing one frame.
    #[must_use]
    pub fn view(&self) -> ViewSnapshot {
        let message = self
            .ui
            .status
            .as_ref()
            .filter(|(_, expires)| *expires > self.now_ms)
            .map(|(m, _)| m.clone());
        let roll = self.roll_view();
        let arrangement = (self.ui.screen == Screen::Arrangement).then(|| self.arrangement_view());
        ViewSnapshot {
            title: self.title(),
            screen: self.ui.screen,
            mode: self.ui.mode,
            status: self.status_line((&roll, arrangement.as_ref()), message.as_deref()),
            status_message: message,
            command_line: (self.ui.mode == Mode::Command).then(|| self.ui.command_line.clone()),
            transport: self.transport_view(),
            audio: self.audio_view(),
            roll,
            arrangement,
            patch_name: self
                .edited_patch_spec()
                .map_or_else(String::new, |p| p.name.clone()),
            kit_name: self.edited_kit().map(|k| k.name.clone()),
            instrument: (self.ui.screen == Screen::Instrument).then(|| self.instrument_view()),
            mixer: (self.ui.screen == Screen::Mixer).then(|| self.mixer_view()),
            picker: self.ui.picker.as_ref().map(|p| PickerView {
                title: p.purpose.title(),
                items: p.items.iter().map(|i| i.label.clone()).collect(),
                selected: p.selected,
            }),
            help: self.ui.help.then(|| self.help_groups()),
        }
    }

    fn title(&self) -> String {
        let mut title = self.project.meta.title.clone();
        if title.is_empty() {
            title = "Untitled".to_owned();
        }
        if let Some(path) = &self.song_path {
            title.push_str(&format!(" ({})", path.display()));
        }
        if self.dirty {
            title.push('*');
        }
        title
    }

    fn status_line(
        &self,
        (roll, arrangement): (&RollView, Option<&ArrangementView>),
        message: Option<&str>,
    ) -> String {
        let mode = match self.ui.mode {
            Mode::Command => "COMMAND",
            Mode::Text => "TEXT",
            Mode::Visual => "VISUAL",
            _ => "NORMAL",
        };
        let mut line = format!("{mode}  {}", self.ui.screen.label());
        if self.ui.screen == crate::Screen::Pattern && roll.pattern_name.is_some() {
            let ui = &self.ui.roll;
            let vel = roll
                .cursor
                .note_velocity
                .map_or_else(|| "-".to_owned(), |v| v.to_string());
            let step = ui.cursor_tick / roll.snap_ticks.max(1) + 1;
            let steps = (roll.length_ticks.max(1) + roll.snap_ticks - 1) / roll.snap_ticks.max(1);
            line.push_str(&format!(
                "  {} step {step}/{steps} vel {vel}",
                self.cursor_row_name()
            ));
            if self.ui.mode == Mode::Visual {
                line.push_str(&format!("  {} notes", self.selected_notes().len()));
            }
        }
        if let Some(arrangement) = arrangement {
            let pattern = self.edited_pattern().map_or("-", |p| p.name.as_str());
            line.push_str(&format!("  {}  pat: {pattern}", arrangement.clip_status));
        }
        if self.ui.screen == Screen::Mixer {
            line.push_str(&format!("  {}", self.mixer_focus_name()));
        }
        if let Some(m) = message {
            line.push_str(&format!("  | {m}"));
        }
        line.push_str("    ");
        line.push_str(&self.hint_line(line.width()));
        line
    }

    fn audio_view(&self) -> AudioView {
        match &self.audio {
            #[cfg(test)]
            _ if self.recorder.is_some() => AudioView::Disabled,
            AudioState::Disabled => AudioView::Disabled,
            AudioState::Failed(msg) => AudioView::Failed(msg.clone()),
            AudioState::Running(a) => {
                let err = a.handle.shared.stream_error();
                let master = self.meters.master();
                let (peak_db, peak_hold_db) = master.loudest();
                AudioView::Running {
                    device: a.device.clone(),
                    fader_db: self.project.mixer.master.fader_db,
                    peak_db,
                    peak_hold_db,
                    master_peak_l_db: master.peak_db[0],
                    master_peak_r_db: master.peak_db[1],
                    cpu: a.cpu,
                    xruns: a.xruns_base + a.handle.shared.xruns(),
                    stream_error: (err != StreamErrorCode::None).then_some(err),
                }
            }
            AudioState::Recovering(r) => AudioView::Recovering {
                reason: r.reason.to_string(),
                failures: r.failures,
                retry_in_ms: r.next_try_ms.saturating_sub(self.now_ms),
                last_error: r.last_error.clone(),
            },
        }
    }

    pub(crate) fn playhead_tick(&self) -> Tick {
        match &self.audio {
            AudioState::Running(a) => a.handle.shared.playhead_ticks(),
            AudioState::Recovering(r) => r.resume.tick,
            _ => 0,
        }
    }

    fn transport_view(&self) -> TransportView {
        let tick = self.playhead_tick();
        let tempo = &self.project.timing.tempo;
        // One frame per millisecond: the tempo map gives wall-clock time.
        let segs = tempo_segments(tempo, 1000);
        let bpm = tempo
            .iter()
            .rev()
            .find(|p| p.tick <= tick)
            .or_else(|| tempo.first())
            .map_or(120.0, |p| p.bpm);
        TransportView {
            playing: self.playing,
            playhead_tick: tick,
            position_ms: frame_of(tick, &segs),
            bpm,
            time_signature: self.project.timing.time_signature,
            loop_region: self.project.loop_region.map(|l| (l.start, l.end)),
            loops_wrapped: self.loops_wrapped,
            snap_label: self.snap_label(),
            follow: self.ui.follow,
        }
    }

    /// The snap of the screen being edited.
    fn snap_label(&self) -> &'static str {
        match self.ui.screen {
            Screen::Arrangement => self.ui.arr.snap().label(),
            _ => SNAPS[self.ui.roll.snap_index.min(SNAPS.len() - 1)].label,
        }
    }

    /// The bindings of the current screen and of the global scope; the Pattern
    /// screen also lists its Visual-mode and velocity-lane bindings after its
    /// Normal ones.
    fn help_groups(&self) -> Vec<HelpGroup> {
        let screen = self.help_screen_scope();
        let mut tables = vec![(Mode::Normal, screen)];
        if screen == Scope::Pattern {
            tables.push((Mode::Visual, screen));
            tables.push((Mode::Normal, Scope::Lane));
        }
        tables.push((Mode::Normal, Scope::Global));
        tables
            .into_iter()
            .filter_map(|(mode, scope)| {
                let entries = self.help_entries(mode, scope);
                (!entries.is_empty()).then_some(HelpGroup {
                    scope,
                    mode,
                    entries,
                })
            })
            .collect()
    }

    /// The bindings of one table, the chords of one action on one line. Global
    /// chords the screen scope rebinds are left out: they do not work there.
    fn help_entries(&self, mode: Mode, scope: Scope) -> Vec<HelpEntry> {
        let mut entries: Vec<HelpEntry> = Vec::new();
        let bindings = self
            .keymap
            .bindings(mode, scope)
            .into_iter()
            .filter(|(chord, _)| !self.shadowed_by_screen(mode, scope, *chord));
        for (chord, action) in bindings {
            match entries.last_mut() {
                Some(last) if last.action == action => {
                    last.chords.push('/');
                    last.chords.push_str(&chord.to_string());
                }
                _ => entries.push(HelpEntry {
                    chords: chord.to_string(),
                    action,
                    description: self.help_description(scope, action),
                }),
            }
        }
        entries
    }

    /// The action's description, or what it does on a drum track instead.
    fn help_description(&self, scope: Scope, action: Action) -> &'static str {
        match (scope, action) {
            (Scope::Instrument, Action::CursorOctaveUp) if self.edited_kit().is_some() => {
                "Next pad"
            }
            (Scope::Instrument, Action::CursorOctaveDown) if self.edited_kit().is_some() => {
                "Previous pad"
            }
            (_, Action::PickerOpen) if self.edited_kit().is_some() => "Choose the pad's sound",
            (Scope::Pattern, _) if self.edited_kit().is_some() => drum_description(action),
            _ => action.description(),
        }
    }

    /// The scope that takes the keys before Global: the insert editor's while
    /// it is open (it replaces the Mixer table), else the screen's.
    fn help_screen_scope(&self) -> Scope {
        if self.ui.screen == Screen::Mixer && self.ui.mixer.editor.is_some() {
            Scope::MixerEditor
        } else {
            self.ui.screen.scope()
        }
    }

    /// A global chord that the scope in front of it binds too.
    fn shadowed_by_screen(&self, mode: Mode, scope: Scope, chord: KeyChord) -> bool {
        scope == Scope::Global
            && self
                .keymap
                .lookup(mode, &[self.help_screen_scope()], chord)
                .is_some()
    }
}

/// What an action of the Pattern screen does in the drum grid.
fn drum_description(action: Action) -> &'static str {
    match action {
        Action::CursorOctaveUp => "Top pad",
        Action::CursorOctaveDown => "Bottom pad",
        Action::NoteToggle => "Toggle the hit",
        Action::NoteShorter | Action::NoteLonger => "No length for drum hits",
        _ => action.description(),
    }
}
