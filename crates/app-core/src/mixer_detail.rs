//! The line under the strips: what the cursor strip is set to, and the
//! selected insert or send (M12 2.8). A typed fader entry replaces it.

use project::ids::StripId;
use project::model::{Output, Tap};

use crate::app::{App, METER_FLOOR_DB};
use crate::mixer_ui::Area;
use crate::mixer_view::{kind_name, level_text, pan_text};
use crate::param_list::{EntryTarget, prompt};

impl App {
    /// The detail line of the cursor strip.
    pub(crate) fn mixer_detail(&self) -> String {
        if let Some(typed) = self.mixer_entry_text() {
            return typed;
        }
        let strip = self.ui.mixer.cursor;
        let mut parts = vec![self.strip_summary(strip)];
        match self.ui.mixer.area {
            Area::Level => {}
            Area::Inserts => parts.extend(self.insert_detail(strip)),
            Area::Sends => parts.extend(self.send_detail(strip)),
        }
        parts.join("  ")
    }

    /// What has the keys on the Mixer, for the status line.
    pub(crate) fn mixer_focus_name(&self) -> &'static str {
        match self.ui.mixer.area {
            _ if self.ui.mixer.editor.is_some() => "EDITOR",
            Area::Level => "LEVEL",
            Area::Inserts => "INSERTS",
            Area::Sends => "SENDS",
        }
    }

    /// The prompt and text of a fader or send level being typed.
    fn mixer_entry_text(&self) -> Option<String> {
        let entry = self.ui.entry.as_ref()?;
        let (label, row) = match entry.target {
            EntryTarget::Fader(_) => ("Fader", crate::mixer_edit::FADER_ROW),
            EntryTarget::SendLevel { .. } => ("Send", crate::mixer_sends::SEND_ROW),
            _ => return None,
        };
        Some(format!("{}{}", prompt(label, &row), entry.text))
    }

    /// The name of a strip.
    pub(crate) fn strip_name(&self, strip: StripId) -> String {
        match strip {
            StripId::Track(t) => self
                .project
                .tracks
                .iter()
                .find(|x| x.id == t)
                .map(|t| t.name.clone()),
            StripId::Return(r) => self
                .project
                .mixer
                .returns
                .iter()
                .find(|x| x.id == r)
                .map(|r| r.name.clone()),
            StripId::Master => Some("Master".to_owned()),
            StripId::Channel(p) => self.project.patch(p).map(|p| p.name.clone()),
        }
        .unwrap_or_default()
    }

    /// Name, levels and meter readings of a strip.
    fn strip_summary(&self, strip: StripId) -> String {
        let mut text = format!(
            "{}  fader {}",
            self.strip_name(strip),
            level_text(self.strip_fader_db(strip))
        );
        if let Some(model) = self.strip_model(strip) {
            text.push_str(&format!(
                "  trim {:.1}  pan {}",
                model.trim_db,
                pan_text(model.pan)
            ));
            if model.output == Output::None {
                text.push_str("  out key-only");
            }
        } else {
            let limiter = self.project.mixer.master.limiter;
            text.push_str(&format!("  ceiling {:.1} dB", limiter.ceiling_db));
        }
        text.push_str(&self.meter_summary(strip));
        text
    }

    /// `  gr 4.2  rms -18.5`, with the reduction shown only while there is some.
    fn meter_summary(&self, strip: StripId) -> String {
        let Some(slot) = self.strip_index(strip) else {
            return String::new();
        };
        let meter = &self.meters.slots[slot];
        let rms = meter.rms_db[0].max(meter.rms_db[1]);
        let rms = if rms <= METER_FLOOR_DB {
            "-inf".to_owned()
        } else {
            format!("{rms:.1}")
        };
        let gr = if meter.gr_db > 0.05 {
            format!("  gr {:.1}", meter.gr_db)
        } else {
            String::new()
        };
        format!("{gr}  rms {rms}")
    }

    fn insert_detail(&self, strip: StripId) -> Option<String> {
        let inserts = self.strip_inserts(strip);
        let at = usize::from(self.ui.mixer.insert);
        let insert = inserts.get(at)?;
        let mut text = format!(
            "insert {}/{} {}",
            at + 1,
            inserts.len(),
            kind_name(insert.kind)
        );
        if insert.bypass {
            text.push_str(" (bypassed)");
        }
        if let Some(key) = insert.sidechain {
            let source = self.project.tracks.iter().find(|t| t.id == key.track);
            let tap = if key.tap == Tap::PreFader {
                "pre"
            } else {
                "post"
            };
            let name = source.map_or("?", |t| t.name.as_str());
            text.push_str(&format!(" key {name} {tap}"));
            if insert.params.get("key_listen").is_some_and(|v| *v >= 0.5) {
                text.push_str(" (listen)");
            }
        }
        Some(text)
    }

    fn send_detail(&self, strip: StripId) -> Option<String> {
        let sends = self.strip_sends(strip);
        let at = usize::from(self.ui.mixer.send);
        let send = sends.get(at)?;
        let ret = self.project.mixer.returns.iter().find(|r| r.id == send.to);
        let tap = if send.pre_fader { "pre" } else { "post" };
        Some(format!(
            "send {}/{} {} {} dB {tap}",
            at + 1,
            sends.len(),
            ret.map_or("?", |r| r.name.as_str()),
            level_text(send.level_db),
        ))
    }
}
