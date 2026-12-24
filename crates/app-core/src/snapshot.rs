//! Building the [`ViewSnapshot`].

use project::timing::{Tick, frame_of, tempo_segments};
use unicode_width::UnicodeWidthStr;

use crate::action::Action;
use crate::app::{App, AudioState};
use crate::insert;
use crate::key::KeyChord;
use crate::keymap::{Mode, Scope};
use crate::piano::{self, PlayMode};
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
            .map(|(m, _)| m.clone())
            .or_else(|| self.export_progress());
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
            midi: self.midi_connected(),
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
            recover: self.recovery_view(),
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
        let mut line = format!("{}  {}", self.mode_label(), self.ui.screen.label());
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

    /// The status line's first word: the mode, or what the letter keys play.
    fn mode_label(&self) -> String {
        let play = self.play_label();
        match self.ui.mode {
            Mode::Command => "COMMAND".to_owned(),
            Mode::Text => "TEXT".to_owned(),
            Mode::Visual => play.map_or_else(|| "VISUAL".to_owned(), |p| format!("VISUAL {p}")),
            _ => play.unwrap_or_else(|| "NORMAL".to_owned()),
        }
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
            recording: self.recording_now(),
            count_in: self.count_in_beats(),
            click: self.click_always(),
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
    /// Normal ones, and the Channel page the Instrument keys it keeps.
    fn help_groups(&self) -> Vec<HelpGroup> {
        let screen = self.help_screen_scopes();
        let mut tables: Vec<_> = screen.iter().map(|s| (Mode::Normal, *s)).collect();
        if screen == [Scope::Pattern] {
            tables.push((Mode::Visual, Scope::Pattern));
            tables.push((Mode::Normal, Scope::Lane));
        }
        tables.push((Mode::Normal, Scope::Global));
        // The keys of a mode that takes the letters come first, so a small
        // terminal still shows them.
        let play = match self.ui.play_mode {
            PlayMode::Off => None,
            PlayMode::Piano => Some(piano::help_group()),
            PlayMode::Insert => Some(insert::help_group()),
        };
        let bound = tables.into_iter().filter_map(|(mode, scope)| {
            let entries = self.help_entries(mode, scope);
            (!entries.is_empty()).then_some(HelpGroup {
                scope,
                mode,
                entries,
            })
        });
        play.into_iter().chain(bound).collect()
    }

    /// The bindings of one table, the chords of one action on one line. Global
    /// chords the screen scope rebinds are left out: they do not work there.
    fn help_entries(&self, mode: Mode, scope: Scope) -> Vec<HelpEntry> {
        let mut entries: Vec<HelpEntry> = Vec::new();
        let bindings = self
            .keymap
            .bindings(mode, scope)
            .into_iter()
            .filter(|(chord, action)| {
                !self.shadowed_by_screen(mode, scope, *chord) && !self.inert_here(scope, *action)
            });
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
        let channel =
            matches!(scope, Scope::Channel | Scope::Instrument) && self.channel_patch().is_some();
        if let Some(text) = channel.then(|| channel_description(action)).flatten() {
            return text;
        }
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

    /// The scopes that take the keys before Global, the first one first: an
    /// open insert editor's (it replaces the screen's table), the Channel
    /// page's two, else the screen's.
    fn help_screen_scopes(&self) -> Vec<Scope> {
        let channel = self.channel_patch().is_some();
        let editing = if channel {
            self.ui.instrument.channel.editor.is_some()
        } else {
            self.ui.screen == Screen::Mixer && self.ui.mixer.editor.is_some()
        };
        if editing && channel {
            vec![Scope::MixerEditor, Scope::ChannelEditor]
        } else if editing {
            vec![Scope::MixerEditor]
        } else if channel {
            vec![Scope::Channel, Scope::Instrument]
        } else {
            vec![self.ui.screen.scope()]
        }
    }

    /// A chord that a scope in front of this one binds too.
    fn shadowed_by_screen(&self, mode: Mode, scope: Scope, chord: KeyChord) -> bool {
        let screen = self.help_screen_scopes();
        let before = match screen.iter().position(|s| *s == scope) {
            Some(at) => &screen[..at],
            None if scope == Scope::Global => &screen[..],
            None => &[],
        };
        self.keymap.lookup(mode, before, chord).is_some()
    }

    /// The sidechain key of the shared editor table, which a channel has
    /// not.
    fn inert_here(&self, scope: Scope, action: Action) -> bool {
        self.channel_patch().is_some()
            && scope == Scope::MixerEditor
            && action == Action::MixerSidechain
    }
}

/// What a key of the Channel page does there.
fn channel_description(action: Action) -> Option<&'static str> {
    Some(match action {
        Action::ParamNext => "Next row",
        Action::ParamPrev => "Previous row",
        Action::ParamCoarseUp => "Level/pan/send up",
        Action::ParamCoarseDown => "Level/pan/send down",
        Action::ParamFineUp => "Fine step up",
        Action::ParamFineDown => "Fine step down",
        Action::ParamDefault => "0 dB / centre",
        Action::ParamEnterValue => "Type, edit, add, mute",
        Action::MixerEdit => "Edit the effect",
        Action::MixerRemove => "Remove effect / send",
        Action::MixerBypass => "Bypass the effect",
        Action::MixerMoveEarlier => "Move effect up",
        Action::MixerMoveLater => "Move effect down",
        Action::MixerMute => "Mute the pad",
        Action::MixerAlt => "Send pre / post",
        Action::MixerAddReturn => "New reverb return",
        _ => return None,
    })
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
