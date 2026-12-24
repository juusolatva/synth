//! Playing the edited track with the computer keyboard: the piano mode, its
//! layout and the keys held down. Insert mode (`insert.rs`) writes with the
//! same layout.
//!
//! With key releases (kitty protocol) a note lasts as long as its key is down.
//! Without them a press is an audition with a gate that repeats extend.

use engine::Command;
use project::model::{InstrumentRef, KitSpec, Track};

use crate::action::Action;
use crate::app::{AUDITION_MS, App, Audition, AuditionReq};
use crate::help::text_group;
use crate::key::{Key, KeyChord, KeyInput, KeyPhase};
use crate::keymap::{Mode, Scope};
use crate::view::HelpGroup;

/// Two-row piano layout, in semitones above the octave's C. `ö` and `ä` are
/// the same physical keys as `;` and `'` on Nordic layouts.
const LAYOUT: [(char, u8); 20] = [
    ('a', 0),
    ('w', 1),
    ('s', 2),
    ('e', 3),
    ('d', 4),
    ('f', 5),
    ('t', 6),
    ('g', 7),
    ('y', 8),
    ('h', 9),
    ('u', 10),
    ('j', 11),
    ('k', 12),
    ('o', 13),
    ('l', 14),
    ('p', 15),
    (';', 16),
    ('\'', 17),
    ('ö', 16),
    ('ä', 17),
];

/// The semitones of the white keys: on a drum track the n-th of them plays
/// the n-th pad.
const WHITE: [u8; 11] = [0, 2, 4, 5, 7, 9, 11, 12, 14, 16, 17];

pub(crate) const OCTAVE_DOWN: char = 'z';
pub(crate) const OCTAVE_UP: char = 'x';
pub(crate) const MAX_OCTAVE: u8 = 8;
/// `a` is C4 (MIDI 60).
const DEFAULT_OCTAVE: u8 = 4;
const VELOCITY: u8 = 100;
const NEEDS_KITTY: &str = "Held notes need a kitty-capable terminal: notes use :gate";

/// The help overlay's rows of the piano keys.
const HELP: [(&str, &str); 8] = [
    ("a s d f g h j", "White keys"),
    ("w e t y u", "Black keys"),
    ("k o l p ; '", "Next octave"),
    ("z/x", "Octave -/+"),
    ("a s d ... '", "Drum pads"),
    ("esc", "Leave piano"),
    ("AltGr", "Off in kitty"),
    ("Caps Lock", "Unsupported"),
];

/// What the letter keys do, beside `ui.mode`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum PlayMode {
    /// What the keymap says.
    #[default]
    Off,
    /// They play the edited track.
    Piano,
    /// They write notes into the edited pattern, step by step.
    Insert,
}

/// A key held down and the note it started.
#[derive(Debug, Clone, Copy)]
struct HeldKey {
    key: char,
    track: u8,
    pitch: u8,
}

/// The state of the computer keyboard as an instrument.
#[derive(Debug)]
pub(crate) struct Piano {
    held: Vec<HeldKey>,
    octave: u8,
    /// Whether the terminal reports key releases; `None` until it was asked.
    releases: Option<bool>,
}

impl Default for Piano {
    fn default() -> Self {
        Self {
            held: Vec::new(),
            octave: DEFAULT_OCTAVE,
            releases: None,
        }
    }
}

/// The layout or octave key of `chord`: an unshifted one without modifiers.
fn note_key(chord: KeyChord) -> Option<char> {
    let mods = chord.mods();
    let Key::Char(c) = chord.key() else {
        return None;
    };
    let ours = c == OCTAVE_DOWN || c == OCTAVE_UP || semitone(c).is_some();
    (ours && !mods.ctrl && !mods.alt).then_some(c)
}

pub(crate) fn semitone(key: char) -> Option<u8> {
    LAYOUT.iter().find(|(c, _)| *c == key).map(|(_, s)| *s)
}

/// The layout key a release belongs to: Shift may have changed the character
/// since the press.
fn released_key(c: char) -> char {
    let mut lower = c.to_lowercase();
    let folded = match (lower.next(), lower.next()) {
        (Some(l), None) => l,
        _ => c,
    };
    match folded {
        ':' => ';',
        '"' | '*' => '\'',
        other => other,
    }
}

impl App {
    /// Handles a key with its phase; [`App::dispatch_key`] is a press.
    pub fn dispatch_input(&mut self, input: KeyInput) {
        match input.phase {
            KeyPhase::Release => self.key_released(input.chord),
            // A held note key repeats; its note is already sounding.
            KeyPhase::Repeat if self.holds_notes(input.chord) => {}
            // Nor does a held `r` start and stop recording over and over.
            KeyPhase::Repeat if self.records(input.chord) => {}
            KeyPhase::Press | KeyPhase::Repeat => self.dispatch_key(input.chord),
        }
    }

    /// Whether `chord` is bound to recording here.
    fn records(&self, chord: KeyChord) -> bool {
        let scopes = self.key_scopes();
        self.keymap
            .lookup_with_fallback(self.ui.mode, &scopes, chord)
            == Some(Action::TransportRecord)
    }

    /// Whether the frontend should report key releases now: piano mode is on
    /// and no command line, text entry or overlay has the keys.
    #[must_use]
    pub fn wants_key_releases(&self) -> bool {
        self.ui.play_mode == PlayMode::Piano && self.letters_taken()
    }

    /// Whether the letter keys play or write now: a mode that takes them is on
    /// and no command line, text entry or overlay has the keys.
    pub(crate) fn letters_taken(&self) -> bool {
        self.ui.play_mode != PlayMode::Off
            && matches!(self.ui.mode, Mode::Normal | Mode::Visual)
            && self.ui.entry.is_none()
            && !self.ui.overlay_open()
    }

    /// Whether the frontend said it reports releases; `None` until it did.
    #[must_use]
    pub fn key_releases(&self) -> Option<bool> {
        self.piano.releases
    }

    /// Tells the app whether key releases arrive while it wants them.
    pub fn set_key_releases(&mut self, on: bool) {
        self.piano.releases = Some(on);
        self.note_missing_releases();
    }

    fn note_missing_releases(&mut self) {
        if self.piano.releases == Some(false) {
            self.set_status(NEEDS_KITTY);
        }
    }

    /// Ends every note played by hand: the frontend lost the keyboard's focus,
    /// or the keys stopped playing.
    pub fn release_keys(&mut self) {
        self.end_keys_on(|_| true);
        self.flush();
    }

    /// Ends the notes played by hand on the tracks `on` selects.
    pub(crate) fn end_keys_on(&mut self, on: impl Fn(u8) -> bool) {
        let (ended, kept): (Vec<HeldKey>, Vec<HeldKey>) =
            self.piano.held.drain(..).partition(|h| on(h.track));
        self.piano.held = kept;
        for (i, h) in ended.iter().enumerate() {
            let sent = ended[..i]
                .iter()
                .any(|o| (o.track, o.pitch) == (h.track, h.pitch));
            if !sent {
                self.note_off(h.track, h.pitch);
            }
        }
        self.end_auditions_where(|a| a.live && on(a.track));
    }

    /// Releases the held notes once the letter keys no longer play.
    pub(crate) fn end_keys_if_not_taken(&mut self) {
        if !self.wants_key_releases() {
            self.end_keys_on(|_| true);
        }
    }

    /// Forgets the held keys without a note-off: the engine is a new one.
    pub(crate) fn forget_keys(&mut self) {
        self.piano.held.clear();
    }

    pub(crate) fn toggle_piano(&mut self) {
        if self.ui.play_mode == PlayMode::Piano {
            self.ui.play_mode = PlayMode::Off;
        } else {
            self.ui.play_mode = PlayMode::Piano;
            self.note_missing_releases();
        }
    }

    /// The status line's name of the play mode, e.g. `PIANO C4`.
    pub(crate) fn play_label(&self) -> Option<String> {
        let name = match self.ui.play_mode {
            PlayMode::Off => return None,
            PlayMode::Piano => "PIANO",
            PlayMode::Insert => "INSERT",
        };
        Some(format!("{name} C{}", self.piano.octave))
    }

    /// `z` and `x`.
    pub(crate) fn shift_octave(&mut self, up: bool) {
        let octave = self.piano.octave;
        self.set_octave(Some(if up {
            octave + 1
        } else {
            octave.saturating_sub(1)
        }));
    }

    /// `:octave [N]`: sets the octave of the `a` key, or shows it.
    pub(crate) fn set_octave(&mut self, octave: Option<u8>) {
        if let Some(octave) = octave {
            self.piano.octave = octave.min(MAX_OCTAVE);
        }
        self.set_status(format!("Octave {}", self.piano.octave));
    }

    /// Whether `chord` plays, writes or moves the octave instead of what the
    /// keymap says.
    pub(crate) fn takes_play_key(&self, chord: KeyChord) -> bool {
        self.takes_note_key(chord) || self.step_key(chord).is_some()
    }

    fn takes_note_key(&self, chord: KeyChord) -> bool {
        self.wants_key_releases() && note_key(chord).is_some()
    }

    /// Whether `chord` is a note key that is held until its release.
    fn holds_notes(&self, chord: KeyChord) -> bool {
        self.piano.releases == Some(true)
            && self.takes_note_key(chord)
            && note_key(chord).and_then(semitone).is_some()
    }

    /// A press of `chord` for the piano or Insert mode. Returns whether it
    /// took the key.
    pub(crate) fn play_key(&mut self, chord: KeyChord) -> bool {
        if let Some(key) = self.step_key(chord) {
            self.run_step_key(key);
            return true;
        }
        if !self.takes_note_key(chord) {
            return false;
        }
        match note_key(chord) {
            Some(OCTAVE_DOWN) => self.shift_octave(false),
            Some(OCTAVE_UP) => self.shift_octave(true),
            Some(key) => self.press_note(key),
            None => {}
        }
        true
    }

    fn kit_of(&self, track: &Track) -> Option<&KitSpec> {
        match track.instrument {
            InstrumentRef::DrumKit(id) => self.project.kit(id),
            InstrumentRef::Synth(_) => None,
        }
    }

    /// The pitch `key` plays on the edited track: a chromatic note, or on a
    /// drum track the pad of a white key.
    pub(crate) fn key_pitch(&self, key: char, track: &Track) -> Option<u8> {
        let semitone = semitone(key)?;
        match self.kit_of(track) {
            Some(kit) => {
                let pad = WHITE.iter().position(|w| *w == semitone)?;
                kit.pads.get(pad).map(|p| p.note)
            }
            None => Some((12 * (self.piano.octave + 1) + semitone).min(127)),
        }
    }

    fn press_note(&mut self, key: char) {
        let Some(track) = self.play_track() else {
            return;
        };
        let Some(pitch) = self.key_pitch(key, track) else {
            return;
        };
        let track = track.slot.0;
        if self.engine_rate().is_none() {
            self.set_error("No audio");
        } else if self.piano.releases == Some(true) {
            self.hold(HeldKey { key, track, pitch });
        } else {
            self.tap(pitch);
        }
    }

    /// Starts a note that lasts until its key is released.
    fn hold(&mut self, new: HeldKey) {
        // A second press without a release: end the first note.
        if let Some(i) = self.piano.held.iter().position(|h| h.key == new.key) {
            let old = self.piano.held.remove(i);
            self.note_off(old.track, old.pitch);
        }
        self.outbox.push(Command::NoteOn {
            track: new.track,
            pitch: new.pitch,
            vel: VELOCITY,
        });
        self.piano.held.push(new);
    }

    /// Without releases: a drum hit, or a note for the gate that repeats
    /// extend.
    fn tap(&mut self, pitch: u8) {
        let drums = self.play_track().is_some_and(|t| self.kit_of(t).is_some());
        // Only a new note can be recorded as one: a repeat extends the gate.
        let slot = self.play_track().map(|t| t.slot.0);
        let sounding = |a: &Audition| a.pitch == pitch && Some(a.track) == slot;
        if drums || !self.auditions.iter().any(sounding) {
            self.note_is_gated(pitch);
        }
        self.audition(AuditionReq {
            pitch,
            vel: VELOCITY,
            gate_ms: if drums {
                AUDITION_MS as u32
            } else {
                self.gate_ms
            },
            retrigger: drums,
            live: true,
        });
    }

    /// Ends the note of a released key, unless another key still holds it.
    fn key_released(&mut self, chord: KeyChord) {
        let Key::Char(c) = chord.key() else {
            return;
        };
        let key = released_key(c);
        let Some(i) = self.piano.held.iter().position(|h| h.key == key) else {
            return;
        };
        let h = self.piano.held.remove(i);
        let still_held = self
            .piano
            .held
            .iter()
            .any(|o| (o.track, o.pitch) == (h.track, h.pitch));
        if !still_held {
            self.note_off(h.track, h.pitch);
        }
        self.flush();
    }

    fn note_off(&mut self, track: u8, pitch: u8) {
        self.outbox.push(Command::NoteOff { track, pitch });
    }

    /// `Esc` in Normal mode: ends a selection or the lane's focus, and leaves
    /// piano or Insert mode.
    pub(crate) fn normal_mode(&mut self) {
        if self.ui.mode != Mode::Visual {
            self.ui.play_mode = PlayMode::Off;
        }
        self.leave_visual();
    }
}

/// The help group of the piano keys.
pub(crate) fn help_group() -> HelpGroup {
    text_group(Scope::Piano, Mode::Normal, HELP)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_help_names_every_key_of_the_layout() {
        let named: Vec<&str> = HELP
            .iter()
            .flat_map(|(keys, _)| keys.split_whitespace())
            .collect();
        for (key, _) in LAYOUT {
            // `ö` `ä` are the keys of `;` `'` on a Nordic layout.
            let listed = named.contains(&key.to_string().as_str());
            assert!(listed || !key.is_ascii(), "{key} is not in the help");
        }
    }
}
