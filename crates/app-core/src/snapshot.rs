//! Building the [`ViewSnapshot`].

use project::model::Pattern;
use project::timing::{Tick, bar_len_ticks, beat_len_ticks, frame_of, tempo_segments};
use std::ops::Range;

use crate::app::{App, AudioState};
use crate::keymap::{Mode, Scope};
use crate::note_name;
use crate::roll_math::{Window, note_under, visible_range};
use crate::snap::SNAPS;
use crate::view::{
    AudioView, HelpEntry, HelpGroup, PickerView, Screen, TransportView, ViewSnapshot,
};
use crate::view_roll::{RollNote, RollView};
use engine::StreamErrorCode;

/// Key hints at the end of the status line.
const HINTS: &str = "?:help  q:quit";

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
        ViewSnapshot {
            title: self.title(),
            screen: self.ui.screen,
            mode: self.ui.mode,
            status: self.status_line(&roll, message.as_deref()),
            status_message: message,
            command_line: (self.ui.mode == Mode::Command).then(|| self.ui.command_line.clone()),
            transport: self.transport_view(),
            audio: self.audio_view(),
            roll,
            patch_name: self
                .edited_patch_spec()
                .map_or_else(String::new, |p| p.name.clone()),
            instrument: (self.ui.screen == Screen::Instrument).then(|| self.instrument_view()),
            picker: self.ui.picker.as_ref().map(|p| PickerView {
                items: p.items.iter().map(|i| i.name.clone()).collect(),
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

    fn status_line(&self, roll: &RollView, message: Option<&str>) -> String {
        let mode = match self.ui.mode {
            Mode::Command => "COMMAND",
            Mode::Text => "TEXT",
            _ => "NORMAL",
        };
        let mut line = format!("{mode}  {}", self.ui.screen.label());
        if self.ui.screen == crate::Screen::Pattern && roll.pattern_name.is_some() {
            let vel = roll
                .cursor_velocity
                .map_or_else(|| "-".to_owned(), |v| v.to_string());
            line.push_str(&format!(
                "  {} step {}/{} vel {vel}",
                note_name(roll.cursor_pitch),
                roll.cursor_tick / roll.snap_ticks.max(1) + 1,
                roll.steps()
            ));
        }
        if let Some(m) = message {
            line.push_str(&format!("  | {m}"));
        }
        line.push_str("    ");
        line.push_str(HINTS);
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
                AudioView::Running {
                    device: a.device.clone(),
                    fader_db: a.fader_db,
                    peak_db: a.peak_db,
                    peak_hold_db: a.hold.peak_hold_db,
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

    fn playhead_tick(&self) -> Tick {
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
        }
    }

    fn roll_view(&self) -> RollView {
        let ui = &self.ui.roll;
        let pattern = self.edited_pattern();
        let window = Window {
            cols: self.ui.viewport.roll_cols.max(1),
            ticks_per_col: ui.ticks_per_col(),
        };
        let shown = visible_range(ui.scroll_tick, window);
        let playhead = pattern.and_then(|pat| {
            let clip = self.slot0_track()?.clips.iter().find(|c| {
                c.pattern == pat.id && (c.start..c.start + c.length).contains(&self.playhead_tick())
            })?;
            Some((self.playhead_tick() - clip.start + clip.offset).rem_euclid(pat.length.max(1)))
        });
        let ts = self.project.timing.time_signature;
        RollView {
            pattern_name: pattern.map(|p| p.name.clone()),
            length: pattern.map_or(0, |p| p.length),
            snap_ticks: ui.snap_ticks(),
            snap_label: SNAPS[ui.snap_index.min(SNAPS.len() - 1)].label,
            beat_ticks: beat_len_ticks(ts),
            bar_ticks: bar_len_ticks(ts),
            scroll_tick: ui.scroll_tick,
            cols: window.cols,
            ticks_per_col: window.ticks_per_col,
            cursor_tick: ui.cursor_tick,
            cursor_pitch: ui.cursor_pitch,
            cursor_velocity: pattern
                .and_then(|p| note_under(p, ui.cursor_tick, ui.cursor_pitch))
                .map(|n| n.velocity),
            pitch_top: ui.pitch_top,
            notes: pattern.map_or_else(Vec::new, |p| windowed_notes(p, &shown)),
            playhead,
        }
    }

    /// The bindings of the current screen and of the global scope.
    fn help_groups(&self) -> Vec<HelpGroup> {
        [self.ui.screen.scope(), Scope::Global]
            .into_iter()
            .filter_map(|scope| {
                let mut entries: Vec<HelpEntry> = Vec::new();
                for (chord, action) in self.keymap.bindings(Mode::Normal, scope) {
                    match entries.last_mut() {
                        Some(last) if last.action == action => {
                            last.chords.push('/');
                            last.chords.push_str(&chord.to_string());
                        }
                        _ => entries.push(HelpEntry {
                            chords: chord.to_string(),
                            action,
                            description: action.description(),
                        }),
                    }
                }
                (!entries.is_empty()).then_some(HelpGroup { scope, entries })
            })
            .collect()
    }
}

/// The notes of `pattern` that touch the `shown` ticks. Notes starting at or
/// after the pattern end never play and are left out.
fn windowed_notes(pattern: &Pattern, shown: &Range<Tick>) -> Vec<RollNote> {
    pattern
        .notes
        .iter()
        .filter(|n| n.start < pattern.length)
        .filter(|n| n.start < shown.end && n.start + n.length > shown.start)
        .map(|n| RollNote {
            start: n.start,
            length: n.length,
            pitch: n.pitch,
            velocity: n.velocity,
            cut_left: n.start < shown.start,
            cut_right: n.start + n.length > shown.end,
        })
        .collect()
}
