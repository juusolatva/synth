//! Building the [`ViewSnapshot`].

use project::timing::{Tick, frame_of, tempo_segments};
use unicode_width::UnicodeWidthStr;

use crate::app::{App, AudioState};
use crate::keymap::Mode;
use crate::snap::SNAPS;
use crate::view::{AudioView, PickerView, Screen, TransportView, ViewSnapshot, bar_beat_tick};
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
                details: p.items.iter().map(|i| i.detail.clone()).collect(),
                selected: p.selected,
            }),
            help: self.help_view(),
            question: self.recovery_view().or_else(|| self.question_view()),
            prompt: self.prompt_view(),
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
            line.push_str(&self.arrangement_status(arrangement));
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

    /// What the status line says about the Arrangement's cursor.
    fn arrangement_status(&self, arrangement: &ArrangementView) -> String {
        if self.auto_focused() {
            // The clip keys do not work here; where the cursor is does matter.
            let tick = self.ui.arr.cursor_tick;
            let (bar, beat, rest) = bar_beat_tick(tick, self.project.timing.time_signature);
            return format!("  at {bar}.{beat}.{rest:03}");
        }
        let pattern = self.edited_pattern().map_or("-", |p| p.name.as_str());
        format!("  {}  pat: {pattern}", arrangement.clip_status)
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
            Screen::Arrangement if self.auto_focused() => self.auto_snap().label,
            Screen::Arrangement => self.ui.arr.snap().label(),
            _ => SNAPS[self.ui.roll.snap_index.min(SNAPS.len() - 1)].label,
        }
    }
}
