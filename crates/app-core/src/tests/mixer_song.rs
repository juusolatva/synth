//! The M12 Done-when (PLAN.md section 9): a reverb return, a master chain and
//! a kick-ducked bass built with key actions only on a real in-process engine,
//! saved, reloaded into a fresh app and compared. The clock is explicit (a
//! fixed number of frames per tick, `set_now_ms` by hand), so coalescing and
//! meters are deterministic.
//!
//! Manual checklist before M12 is marked done (what no test can hear): the
//! kick ducks the bass and the pump shows on the GR cell; the reverb return
//! sounds on the bass send; the master compressor's GR moves; delay time
//! changes glide without clicks; a 100x30 terminal looks right; a key-only
//! kick is silent but still ducks; a fader held with `j` is one undo step.

use std::path::Path;

use engine::Engine;
use engine::offline::{RenderOptions, RenderRange, VecSink, render_project};
use engine::state::MixerState;
use project::compile::compile_all;
use project::edit::Edit;
use project::file::project_to_ron;
use project::history::COALESCE_WINDOW_MS;
use project::ids::{StripId, TrackId};
use project::model::{EffectKind, Output, Project, SidechainModel, Tap};

use super::mirror::fresh_state;
use super::mixer_screen::press_keys;
use super::{cleanup, press, render, running, temp_path, type_command};
use crate::{App, Area, KeyChord, MixerViewport, Viewport, default_song};

/// Low, so the debug-build offline renders stay fast.
pub(super) const SR: u32 = 22_050;
/// Frames per tick (10 ms at the engine's 48 kHz).
const TICK_FRAMES: usize = 480;
const TICK_MS: u64 = 10;
/// Between logical steps: longer than the undo coalescing window.
const STEP_GAP_MS: u64 = COALESCE_WINDOW_MS + 200;

/// An app on a real engine and the clock that drives both.
pub(super) struct Rig {
    pub(super) app: App,
    pub(super) engine: Engine,
    clock: u64,
    /// Undo steps the script has made so far, by what each step expected.
    steps: usize,
}

impl Rig {
    pub(super) fn new() -> Self {
        let (app, engine) = running(default_song());
        Self::around(app, engine)
    }

    /// A fresh app on its own engine that has loaded the song at `path`.
    pub(super) fn load(path: &Path) -> Self {
        let mut r = Self::new();
        type_command(&mut r.app, &format!("e {}", path.display()));
        assert!(
            !r.app.status_is_error(),
            "{:?}",
            r.app.view().status_message
        );
        r.check_mirror();
        r
    }

    fn around(mut app: App, engine: Engine) -> Self {
        app.set_viewport(Viewport {
            mixer: MixerViewport {
                strips: 8,
                ..MixerViewport::default()
            },
            ..Viewport::default()
        });
        Self {
            app,
            engine,
            clock: 0,
            steps: 0,
        }
    }

    /// One tick: the app polls and flushes, the engine renders a block.
    pub(super) fn tick(&mut self) {
        self.clock += TICK_MS;
        self.app.tick(self.clock);
        render(&mut self.engine, TICK_FRAMES);
    }

    /// The engine has everything the project says (a from-scratch build).
    pub(super) fn check_mirror(&mut self) {
        for _ in 0..3 {
            self.tick();
        }
        let want = fresh_state(&self.app);
        let got = self.engine.mixer_state();
        assert_mixers_equal(&got, &want);
    }

    /// Presses `keys` as one logical step that makes `edits` undo steps.
    pub(super) fn step(&mut self, keys: &str, edits: usize) {
        let before = self.app.history.undo_len();
        press_keys(&mut self.app, keys);
        self.finish(keys, before, edits);
    }

    /// Runs the command line `text` as one logical step of `edits` undo steps.
    pub(super) fn command(&mut self, text: &str, edits: usize) {
        let before = self.app.history.undo_len();
        press(&mut self.app, "esc");
        type_command(&mut self.app, text);
        self.finish(text, before, edits);
    }

    /// Types `text` into an open entry and confirms it: one undo step.
    fn typed(&mut self, text: &str) {
        let before = self.app.history.undo_len();
        press(&mut self.app, "enter");
        for c in text.chars() {
            self.app.dispatch_key(KeyChord::char(c));
        }
        press(&mut self.app, "enter");
        self.finish(text, before, 1);
    }

    pub(super) fn finish(&mut self, what: &str, before: usize, edits: usize) {
        assert!(
            !self.app.status_is_error(),
            "{what}: {:?}",
            self.app.view().status_message
        );
        assert_eq!(
            self.app.history.undo_len(),
            before + edits,
            "{what}: undo steps"
        );
        self.steps += edits;
        self.clock += STEP_GAP_MS;
        self.app.set_now_ms(self.clock);
        self.check_mirror();
    }

    /// Moves the Mixer cursor to `id`: all the way left, then right.
    pub(super) fn cursor_to(&mut self, id: StripId) {
        for _ in 0..12 {
            press(&mut self.app, "h");
        }
        for _ in 0..12 {
            if self.app.ui.mixer.cursor == id {
                return;
            }
            press(&mut self.app, "l");
        }
        assert_eq!(self.app.ui.mixer.cursor, id);
    }

    pub(super) fn track(&self, name: &str) -> TrackId {
        let tracks = &self.app.project.tracks;
        tracks.iter().find(|t| t.name == name).expect(name).id
    }

    /// The strip view named `name` (`Master` for the master).
    pub(super) fn strip(&self, name: &str) -> crate::StripView {
        let mixer = self.app.view().mixer.expect("the Mixer is open");
        if name == "Master" {
            return mixer.master;
        }
        mixer
            .strips
            .into_iter()
            .find(|s| s.name == name)
            .unwrap_or_else(|| panic!("no strip {name}"))
    }

    /// Plays 5 s: long enough for any GR to fall back to nothing.
    fn play_to_silence(&mut self) {
        for _ in 0..500 {
            self.tick();
        }
    }

    /// Plays `ticks` ticks and returns the largest GR cell seen on `name`.
    fn max_gr(&mut self, name: &str, ticks: usize) -> u16 {
        let mut most = 0;
        for _ in 0..ticks {
            self.tick();
            most = most.max(self.strip(name).meter.gr_eighths);
        }
        most
    }
}

/// Everything the engine mirrors, field by field for a readable failure.
pub(super) fn assert_mixers_equal(got: &MixerState, want: &MixerState) {
    assert_eq!(got.tracks, want.tracks, "track strips");
    assert_eq!(got.returns, want.returns, "return strips");
    assert_eq!(got.master, want.master, "master");
    assert_eq!(got.pan_law, want.pan_law, "pan law");
    assert_eq!(got.routing, want.routing, "routing and keys");
    assert_eq!(got.instruments, want.instruments, "instruments");
    assert_eq!(got.subs, want.subs, "channel strips");
}

pub(super) fn render_song(p: &Project) -> Vec<f32> {
    let options = RenderOptions {
        sample_rate: SR,
        range: RenderRange::Song,
        ..RenderOptions::default()
    };
    let mut sink = VecSink::default();
    render_project(p, &options, &mut sink, None).expect("render");
    sink.samples
}

/// The first 150 ms after every kick (a beat at 120 bpm) of an interleaved
/// stereo render.
fn after_kicks(samples: &[f32]) -> Vec<f32> {
    let beat = SR as usize / 2 * 2;
    let window = SR as usize * 150 / 1000 * 2;
    samples
        .chunks(beat)
        .flat_map(|c| &c[..window.min(c.len())])
        .copied()
        .collect()
}

pub(super) fn rms_db(samples: &[f32]) -> f32 {
    let sum: f64 = samples.iter().map(|s| f64::from(*s).powi(2)).sum();
    (10.0 * (sum / samples.len().max(1) as f64).max(1e-12).log10()) as f32
}

/// The Bass and Kick tracks with a pattern each (a kick on the quarter
/// notes, bass notes in between) and their patches.
fn compose(r: &mut Rig) {
    r.command("trackname Bass", 1);
    r.step("3 p j enter", 1); // Sub Pluck Bass from the picker
    r.command("bars 1", 1);
    r.step(
        "2 enter l l enter l l enter l l enter l l enter l l enter l l enter l l enter",
        8,
    );
    r.command("track", 1);
    r.command("trackname Kick", 1);
    r.command("newpat 1", 1);
    r.step("2 i", 0);
    r.step("enter l l l l enter l l l l enter l l l l enter", 4);
    r.step("4", 0);
}

fn press_all(r: &mut Rig, keys: &str) {
    press_keys(&mut r.app, keys);
}

/// Steps 2 and 3 of the walk: the reverb return, the send, the ducking
/// compressor, the master chain and the key-only kick.
fn build_mixer(r: &mut Rig) {
    let (bass, kick) = (r.track("Bass"), r.track("Kick"));
    r.cursor_to(StripId::Track(bass));
    r.step("R", 1);
    let ret = &r.app.project.mixer.returns[0];
    assert_eq!(ret.strip.inserts[0].kind, EffectKind::Reverb);
    r.cursor_to(StripId::Track(bass));
    press_all(r, "J J");
    r.step("a enter", 1);
    r.step("L L L", 1);
    assert_eq!(r.app.project.tracks[0].strip.sends[0].level_db, -9.0);
    press_all(r, "K K");
    r.step("a j j enter", 1); // Compressor
    r.step("S j enter", 1); // "Kick pre"
    let want = SidechainModel {
        track: kick,
        tap: Tap::PreFader,
    };
    assert_eq!(
        r.app.project.tracks[0].strip.inserts[0].sidechain,
        Some(want)
    );
    press_all(r, "e");
    r.typed("-30");
    press_all(r, "j");
    r.typed("6");
    press_all(r, "esc");
    r.cursor_to(StripId::Master);
    r.step("a enter", 1); // EQ
    r.step("a j j enter", 1); // Compressor
    press_all(r, "e");
    r.typed("-12");
    press_all(r, "j");
    r.typed("2");
    press_all(r, "esc");
    r.step("K j j j", 1); // a held master fader: one undo step
    r.cursor_to(StripId::Track(kick));
    r.step("o", 1);
    assert_eq!(r.app.project.tracks[1].strip.output, Output::None);
    assert!(r.strip("Kick").solo_disabled, "key-only: solo greyed");
}

/// Step 5: the ducking, heard through the GR cell.
fn check_ducking(r: &mut Rig) {
    r.step("space", 0);
    assert!(r.max_gr("Bass", 100) > 0, "kick playing: Bass is ducked");
    r.step("space", 0);
    r.play_to_silence();
    assert_eq!(r.strip("Bass").meter.gr_eighths, 0, "kick stopped: no GR");
    r.cursor_to(StripId::Track(r.track("Kick")));
    r.step("m", 1);
    r.step("space", 0);
    assert!(r.max_gr("Bass", 100) > 0, "a muted key still ducks");
    r.step("space", 0);
    r.step("m", 1);
}

#[test]
fn reverb_return_master_chain_and_ducked_bass_save_reload_identical() {
    let path = temp_path("mixer-song");
    let mut r = Rig::new();
    compose(&mut r);
    build_mixer(&mut r);
    check_ducking(&mut r);
    let want = r.app.project.clone();
    let mixer_before = r.engine.mixer_state();

    // Save, reload into a fresh app on its own engine.
    type_command(&mut r.app, &format!("w {}", path.display()));
    assert!(!r.app.status_is_error());
    let saved = std::fs::read_to_string(&path).unwrap();
    let mut fresh = Rig::load(&path);
    assert_eq!(fresh.app.history.undo_len(), 0);
    assert_eq!(fresh.app.project, want);
    assert_mixers_equal(&fresh.engine.mixer_state(), &mixer_before);
    assert!(
        fresh.engine.mixer_state().routing.key(0, 0).is_some(),
        "the key is in the reloaded engine"
    );
    assert_eq!(
        compile_all(&fresh.app.project, SR).song_end,
        compile_all(&want, SR).song_end
    );
    let again = temp_path("mixer-song-again");
    type_command(&mut fresh.app, &format!("w {}", again.display()));
    assert_eq!(std::fs::read_to_string(&again).unwrap(), saved);
    assert_eq!(project_to_ron(&fresh.app.project), saved);
    let (a, b) = (render_song(&want), render_song(&fresh.app.project));
    assert!(
        a.iter()
            .map(|x| x.to_bits())
            .eq(b.iter().map(|x| x.to_bits()))
    );
    assert!(a.iter().all(|x| x.is_finite() && x.abs() <= 1.0));

    assert_ducking_in_render(&mut fresh);
    undo_walk(&mut r, &want);
    cleanup(&path);
    cleanup(&again);
}

/// Step 8: undo to the start and redo to the end, one step per edit.
fn undo_walk(r: &mut Rig, end: &Project) {
    assert_eq!(r.app.history.undo_len(), r.steps);
    for _ in 0..r.steps {
        press(&mut r.app, "u");
    }
    assert_eq!(r.app.history.undo_len(), 0);
    assert_eq!(r.app.project, default_song());
    r.check_mirror();
    for _ in 0..r.steps {
        press(&mut r.app, "ctrl-r");
    }
    assert_eq!(&r.app.project, end);
    r.check_mirror();
}

/// Step 6: with the compressor bypassed (through the same keys) the bass is
/// louder by more than 3 dB; the kick is key-only, so only the bass is heard.
/// (Removing the key instead would leave the compressor on the bass's own
/// level, which squashes it as well.)
fn assert_ducking_in_render(r: &mut Rig) {
    let ducked = render_song(&r.app.project);
    press(&mut r.app, "4");
    r.cursor_to(StripId::Track(r.track("Bass")));
    r.step("J b", 1);
    assert!(r.app.project.tracks[0].strip.inserts[0].bypass);
    let open = render_song(&r.app.project);
    let drop = rms_db(&after_kicks(&open)) - rms_db(&after_kicks(&ducked));
    assert!(drop > 3.0, "ducking lowers the bass by {drop} dB");
    assert!(
        ducked
            .iter()
            .chain(&open)
            .all(|x| x.is_finite() && x.abs() <= 1.0)
    );
}

/// Removes every note of the patterns the Bass track plays, so only the
/// kick's key can make the Bass compressor work.
fn silence_bass(r: &mut Rig) {
    let patterns: Vec<_> = r.app.project.tracks[0]
        .clips
        .iter()
        .map(|c| c.pattern)
        .collect();
    for pattern in patterns {
        let notes: Vec<_> = {
            let p = r.app.project.patterns.iter().find(|p| p.id == pattern);
            p.expect("the clip's pattern")
                .notes
                .iter()
                .map(|n| n.id)
                .collect()
        };
        assert!(!notes.is_empty(), "the bass had notes");
        for id in notes {
            assert!(r.app.edit("Clear", Edit::RemoveNote { pattern, id }, None));
        }
    }
    r.check_mirror();
}

/// The duck comes from the kick's key, not from the bass squashing itself:
/// with the Bass silent the compressor can only react to the key, so GR
/// shows while the key is set and is exactly 0 once the key is removed
/// through the UI (the compressor then listens to the silent bass).
#[test]
fn only_the_kick_key_makes_the_silent_bass_compressor_work() {
    let mut r = Rig::new();
    compose(&mut r);
    build_mixer(&mut r);
    silence_bass(&mut r);
    r.step("space", 0);
    let keyed = r.max_gr("Bass", 100);
    r.step("space", 0);
    r.play_to_silence();
    assert!(keyed > 0, "the kick alone ducks the silent bass: {keyed}");
    let bass = StripId::Track(r.track("Bass"));
    r.cursor_to(bass);
    r.app.mixer_select(bass, Area::Inserts);
    r.step("S k enter", 1);
    assert!(r.app.project.tracks[0].strip.inserts[0].sidechain.is_none());
    r.step("space", 0);
    assert_eq!(r.max_gr("Bass", 100), 0, "no key: nothing to react to");
}

#[test]
fn delete_source_track_in_ui_clears_key_and_undo_restores() {
    let mut r = Rig::new();
    compose(&mut r);
    build_mixer(&mut r);
    let before = r.app.project.clone();
    let kick = r.track("Kick");
    assert_eq!(r.app.project.sidechain_users(kick).len(), 1);
    r.cursor_to(StripId::Track(kick));
    r.command("deltrack", 1);
    assert_eq!(r.app.project.tracks.len(), 1);
    assert!(r.app.project.tracks[0].strip.inserts[0].sidechain.is_none());
    assert!(r.engine.mixer_state().routing.key(0, 0).is_none());
    press(&mut r.app, "u");
    assert_eq!(r.app.project, before, "one undo restores track and key");
    r.check_mirror();
    assert!(r.engine.mixer_state().routing.key(0, 0).is_some());
}

#[test]
fn master_fader_keys_survive_reload() {
    let path = temp_path("mixer-master");
    let mut r = Rig::new();
    r.step("4", 0);
    r.cursor_to(StripId::Master);
    r.step("j j j j j", 1);
    assert_eq!(r.app.project.mixer.master.fader_db, -5.0);
    type_command(&mut r.app, &format!("w {}", path.display()));
    let fresh = Rig::load(&path);
    assert_eq!(fresh.app.project.mixer.master.fader_db, -5.0);
    assert_mixers_equal(&fresh.engine.mixer_state(), &r.engine.mixer_state());
    cleanup(&path);
}
