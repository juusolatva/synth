//! The user's own sounds from the keys (PLAN.md 6.4, M17d): saving, loading
//! into another song, renaming, deleting, and the questions on the way.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use engine::offline::{RenderOptions, VecSink, render_project};
use project::edit::Edit;
use project::ids::StripId;
use project::model::{EffectKind, InsertModel, Note, Project};
use project::patch::{ModDest, ModSlot, ModSource, PatchSpec, Preset, Wave};

use super::kit_ops::choose;
use super::mirror::{check, settle};
use super::pointer_arr::{down, up};
use super::{note, one_bar_song, press, status, type_command};
use crate::{Action, App, CellRect, KeyChord, PresetConfig, QuestionView, Viewport, default_song};

/// A folder for the user's presets, removed at the end of the test.
pub(super) struct Home(PathBuf);

impl Home {
    pub(super) fn new() -> Self {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let name = format!("synth-own-sounds-{}-{n}", std::process::id());
        Self(std::env::temp_dir().join(name))
    }

    /// A start of the program on `project`, at the Instrument screen.
    pub(super) fn start_on(&self, project: Project) -> App {
        let mut app = App::mirrored(project);
        app.init_presets(PresetConfig {
            dir: Some(self.0.clone()),
        });
        press(&mut app, "3");
        app
    }

    pub(super) fn start(&self) -> App {
        self.start_on(default_song())
    }

    pub(super) fn path(&self, file: &str) -> PathBuf {
        self.0.join("presets").join(file)
    }

    pub(super) fn put(&self, file: &str, text: &str) {
        std::fs::create_dir_all(self.0.join("presets")).expect("a folder");
        std::fs::write(self.path(file), text).expect("a file");
    }

    pub(super) fn read(&self, file: &str) -> Preset {
        let text = std::fs::read_to_string(self.path(file)).expect(file);
        Preset::from_ron(&text).expect("a preset")
    }

    pub(super) fn files(&self) -> Vec<String> {
        let Ok(dir) = std::fs::read_dir(self.0.join("presets")) else {
            return Vec::new();
        };
        let mut names: Vec<_> = dir
            .map(|e| e.expect("entry").file_name().into_string().expect("utf-8"))
            .collect();
        names.sort();
        names
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(super) fn type_text(app: &mut App, text: &str) {
    for c in text.chars() {
        app.dispatch_key(KeyChord::char(c));
    }
}

/// Answers the open prompt with `text`.
pub(super) fn answer(app: &mut App, text: &str) {
    press(app, "ctrl-u");
    type_text(app, text);
    press(app, "enter");
}

pub(super) fn save_as(app: &mut App, name: &str) {
    press(app, "w");
    answer(app, name);
}

/// The text of the open prompt with its label.
pub(super) fn prompt(app: &App) -> Option<String> {
    let view = app.view();
    Some(format!("{}{}", view.prompt?.label, view.command_line?))
}

/// Why the prompt refused its text.
pub(super) fn refusal(app: &App) -> String {
    let prompt = app.view().prompt.expect("the prompt stays open");
    assert!(prompt.refused, "{prompt:?}");
    prompt.hint
}

pub(super) fn question(app: &App) -> Option<QuestionView> {
    app.view().question
}

/// The picker's rows of the user's own with their detail.
pub(super) fn own_rows(app: &App) -> Vec<(String, String)> {
    let picker = app.view().picker.expect("the picker");
    let rows = picker.items.into_iter().zip(picker.details);
    rows.filter(|(_, detail)| !detail.is_empty()).collect()
}

pub(super) fn selected(app: &App) -> String {
    let picker = app.view().picker.expect("the picker");
    picker.items[picker.selected].clone()
}

/// Opens the picker with the cursor on `label`.
fn pick(app: &mut App, label: &str) {
    press(app, "p");
    let items = app.view().picker.expect("the picker").items;
    let at = items.iter().position(|i| i == label).expect(label);
    press(app, "g");
    for _ in 0..at {
        press(app, "j");
    }
}

pub(super) fn effect(kind: EffectKind, params: &[(&str, f32)]) -> InsertModel {
    InsertModel {
        kind,
        params: params.iter().map(|&(k, v)| (k.to_string(), v)).collect(),
        ..InsertModel::default()
    }
}

/// Sets the edited sound and its effects.
pub(super) fn set_sound(
    app: &mut App,
    change: impl FnOnce(&mut PatchSpec),
    effects: &[InsertModel],
) {
    let mut patch = app.edited_patch_spec().expect("a sound").clone();
    let target = StripId::Channel(patch.id);
    change(&mut patch);
    let add = effects
        .iter()
        .enumerate()
        .map(|(index, insert)| Edit::AddInsert {
            target,
            index,
            insert: insert.clone(),
        });
    let edits = std::iter::once(Edit::SetPatch { patch }).chain(add);
    assert!(app.edit("Setup", Edit::Group(edits.collect()), None));
    settle(app);
}

pub(super) fn chain(app: &App) -> Vec<InsertModel> {
    let patch = app.edited_patch_spec().expect("a sound").id;
    app.channel_chain(patch).to_vec()
}

pub(super) fn drive() -> InsertModel {
    effect(EffectKind::Drive, &[("mode", 3.0), ("drive_db", 21.5)])
}

pub(super) fn delay() -> InsertModel {
    effect(EffectKind::Delay, &[("mix", 0.4)])
}

/// A pedal, an amp, a bypassed effect and knobs of every part of a sound.
fn make_guitar(app: &mut App) {
    let pedals = [
        drive(),
        effect(EffectKind::Cabinet, &[("amp", 3.0), ("type", 3.0)]),
        InsertModel {
            bypass: true,
            ..effect(EffectKind::Reverb, &[("wet", 0.9)])
        },
    ];
    let change = |p: &mut PatchSpec| {
        p.filter.cutoff_hz = 1234.5;
        p.filter.resonance = 0.31;
        p.amp_env.decay_s = 0.77;
        p.oscs[0].wave = Wave::Square;
        p.oscs[1].level = 0.33;
        p.noise.level = 0.07;
        p.mods.0[0] = ModSlot {
            from: ModSource::Lfo2,
            to: ModDest::Cutoff,
            amount: 0.4,
            ..ModSlot::default()
        };
    };
    set_sound(app, change, &pedals);
}

/// One bar, so that rendering it is quick.
fn song(notes: Vec<Note>) -> Project {
    let mut song = one_bar_song();
    song.patterns[0].notes = notes;
    song.next_session_id = 1000;
    song
}

fn riff() -> Vec<Note> {
    vec![
        note(1, 0, 900, 45),
        note(2, 960, 400, 52),
        note(3, 960, 900, 57),
        note(4, 2400, 1200, 40),
    ]
}

fn rendered(project: &Project) -> Vec<f32> {
    let mut sink = VecSink::default();
    let options = RenderOptions {
        max_tail_s: 0.3,
        ..RenderOptions::default()
    };
    render_project(project, &options, &mut sink, None).expect("renders");
    sink.samples
}

#[test]
fn a_saved_sound_is_the_same_bit_for_bit_in_another_song_after_a_restart() {
    let home = Home::new();
    let mut first = home.start_on(song(riff()));
    make_guitar(&mut first);
    let want = rendered(&first.project);
    save_as(&mut first, "My Guitar");
    assert_eq!(status(&first), "Saved My Guitar with 3 effects");
    assert_eq!(home.files(), ["my-guitar.ron"]);
    assert_eq!(rendered(&first.project), want, "saving changes no sound");
    drop(first);

    // Another song: the sound is on a second track with another id, and has
    // knobs and effects of its own.
    let mut second = home.start_on(song(riff()));
    type_command(&mut second, "track");
    let track = second.edited_track().expect("a track").id;
    let mut clip = second.project.tracks[0].clips[0].clone();
    clip.id = project::ids::ClipId(900);
    let to_second = [
        Edit::RemoveClip {
            track: second.project.tracks[0].id,
            id: second.project.tracks[0].clips[0].id,
        },
        Edit::AddClip { track, clip },
    ];
    assert!(second.edit("Setup", Edit::Group(to_second.to_vec()), None));
    second.ui.track = Some(track);
    let other = |p: &mut PatchSpec| {
        p.glide_ms = 80.0;
        p.lfo.rate_hz = 9.0;
        p.oscs[2].level = 0.9;
    };
    set_sound(&mut second, other, &[delay(), delay()]);
    assert_ne!(second.edited_patch_spec().map(|p| p.id.0), Some(1));
    assert_ne!(rendered(&second.project), want);

    let before = second.project.clone();
    choose(&mut second, "My Guitar");
    assert_eq!(status(&second), "My Guitar: with 3 effects, yours replaced");
    let got = rendered(&second.project);
    assert!(got.iter().any(|s| s.abs() > 0.01), "it is heard");
    assert!(got == want, "bit for bit");
    check(&mut second);

    // The comparison would tell.
    let loaded = second.project.clone();
    set_sound(&mut second, |p| p.filter.resonance = 0.32, &[]);
    assert!(rendered(&second.project) != want);
    press(&mut second, "u");
    assert_eq!(second.project, loaded);
    press(&mut second, "u");
    assert_eq!(second.project, before, "loading is one step");
}

#[test]
fn saving_names_the_song_s_synth_sound_in_one_undoable_step() {
    let home = Home::new();
    let mut app = home.start();
    set_sound(&mut app, |p| p.glide_ms = 50.0, &[drive()]);
    save_as(&mut app, "  My Bass ");
    assert_eq!(app.view().patch_name, "My Bass");
    let saved = home.read("my-bass.ron");
    assert_eq!(saved.effects, [drive()]);
    assert_eq!(
        (saved.patch.name.as_str(), saved.patch.glide_ms),
        ("My Bass", 50.0)
    );
    check(&mut app);
    press(&mut app, "p");
    assert_eq!(selected(&app), "My Bass", "the picker finds it");
    press(&mut app, "esc");
    press(&mut app, "u");
    assert_eq!(app.view().patch_name, "Init");
    assert_eq!(home.files(), ["my-bass.ron"], "undo leaves the file");
}

#[test]
fn a_pad_keeps_its_name_and_its_saved_sound_gets_a_number() {
    let home = Home::new();
    let mut app = home.start();
    choose(&mut app, "Drum Kit");
    set_sound(&mut app, |p| p.filter.cutoff_hz = 900.0, &[]);
    let before = app.project.clone();
    press(&mut app, "w");
    assert_eq!(prompt(&app).as_deref(), Some("Save sound as: Kick 2"));
    press(&mut app, "enter");
    assert_eq!(app.project, before, "the kit is as it was");
    assert_eq!(home.read("kick-2.ron").patch.filter.cutoff_hz, 900.0);
    press(&mut app, "w");
    assert_eq!(prompt(&app).as_deref(), Some("Save sound as: Kick 3"));
    press(&mut app, "esc");
    // Onto the next pad, whose name stays too.
    press(&mut app, "K");
    choose(&mut app, "Kick 2");
    assert_eq!(app.view().patch_name, "Snare");
    let snare = app.edited_patch_spec().expect("the pad");
    assert_eq!(snare.filter.cutoff_hz, 900.0);
    press(&mut app, "p");
    assert_eq!(selected(&app), "Kick 2", "found by its sound");
}

#[test]
fn the_prompt_starts_with_a_name_that_can_be_saved() {
    let home = Home::new();
    let mut app = home.start();
    let starts = |app: &mut App, name: &str| {
        press(app, "w");
        assert_eq!(prompt(app), Some(format!("Save sound as: {name}")));
        press(app, "esc");
        assert_eq!(prompt(app), None);
    };
    starts(&mut app, "Init 2");
    choose(&mut app, "Saw Lead");
    starts(&mut app, "Saw Lead 2");
    save_as(&mut app, "saw lead 2");
    starts(&mut app, "saw lead 2");
    choose(&mut app, "Saw Lead");
    starts(&mut app, "Saw Lead 3");
    // A song from elsewhere: the name is not in the folder and is free.
    set_sound(&mut app, |p| p.name = "Theirs".into(), &[]);
    starts(&mut app, "Theirs");
    assert_eq!(home.files(), ["saw-lead-2.ron"]);
}

#[test]
fn a_refused_name_stays_with_the_reason_until_the_next_key() {
    let home = Home::new();
    let mut app = home.start();
    press(&mut app, "w");
    let long = "x".repeat(33);
    for (name, why) in [
        ("", "a name is needed"),
        ("  ", "a name is needed"),
        (long.as_str(), "at most 32 characters"),
        ("SAW lead", "SAW lead is one of the program's own names"),
        ("init", "init is one of the program's own names"),
        ("Drum Kit", "Drum Kit is one of the program's own names"),
        (
            "Synth Track",
            "Synth Track is one of the program's own names",
        ),
    ] {
        answer(&mut app, name);
        assert_eq!(refusal(&app), why);
        assert_eq!(app.view().command_line.as_deref(), Some(name));
    }
    press(&mut app, "backspace");
    assert!(!app.view().prompt.expect("open").refused);
    for _ in 0..40 {
        press(&mut app, "backspace");
    }
    assert_eq!(
        prompt(&app).as_deref(),
        Some("Save sound as: "),
        "still open"
    );
    press(&mut app, "ctrl-c");
    assert_eq!(prompt(&app), None);
    assert_eq!(home.files(), [""; 0]);
    // The next command line is a command again.
    type_command(&mut app, "bpm 90");
    assert_eq!(app.project.timing.tempo[0].bpm, 90.0);
}

#[test]
fn saving_under_a_used_name_asks_and_only_y_replaces() {
    let home = Home::new();
    let mut app = home.start();
    save_as(&mut app, "Bass");
    let old = home.read("bass.ron");
    set_sound(&mut app, |p| p.glide_ms = 99.0, &[]);
    press(&mut app, "w");
    assert_eq!(prompt(&app).as_deref(), Some("Save sound as: Bass"));
    answer(&mut app, "BASS");
    let asked = question(&app).expect("asks");
    assert_eq!(asked.title, "Replace this sound?");
    assert_eq!(asked.lines[0], "Bass");
    assert_eq!(asked.lines[1], home.path("bass.ron").display().to_string());
    // A key held down on the way here, and what is not an answer.
    for key in ["enter", "enter", "w", "space", "D"] {
        press(&mut app, key);
    }
    assert!(question(&app).is_some());
    assert_eq!(home.read("bass.ron"), old);
    // No: back to the name.
    press(&mut app, "n");
    assert_eq!(prompt(&app).as_deref(), Some("Save sound as: BASS"));
    assert_eq!(home.read("bass.ron"), old);
    press(&mut app, "enter");
    press(&mut app, "y");
    assert_eq!(question(&app), None);
    assert_eq!(status(&app), "Saved BASS");
    let new = home.read("bass.ron");
    assert_eq!(
        (new.patch.name.as_str(), new.patch.glide_ms),
        ("BASS", 99.0)
    );
    assert_eq!(home.files(), ["bass.ron"]);
}

#[test]
fn an_unseen_question_is_not_answered() {
    let home = Home::new();
    let mut app = home.start();
    save_as(&mut app, "Bass");
    save_as(&mut app, "Bass");
    assert!(question(&app).is_some());
    let small = Viewport {
        too_small: true,
        ..Viewport::default()
    };
    let before = home.read("bass.ron");
    app.set_viewport(small);
    for key in ["y", "n", "esc"] {
        press(&mut app, key);
        assert!(question(&app).is_some(), "{key}");
    }
    assert_eq!(home.read("bass.ron"), before);
    press(&mut app, "q");
    assert!(app.should_quit(), "as the small terminal says");
}

#[test]
fn a_file_changed_while_the_question_is_open_stays() {
    let home = Home::new();
    let mut app = home.start();
    save_as(&mut app, "Bass");
    save_as(&mut app, "Bass");
    home.put("bass.ron", "someone's");
    press(&mut app, "y");
    let message = status(&app);
    assert_eq!(message, "Bass is not saved: the file was changed meanwhile");
    assert!(app.status_is_error());
    let text = std::fs::read_to_string(home.path("bass.ron")).expect("reads");
    assert_eq!(text, "someone's");
}

#[test]
fn a_failed_save_says_so_and_leaves_the_song() {
    let home = Home::new();
    std::fs::write(&home.0, "a file where the folder should be").expect("a file");
    let mut app = home.start();
    let before = app.project.clone();
    save_as(&mut app, "Bass");
    assert!(
        status(&app).starts_with("Bass is not saved: "),
        "{}",
        status(&app)
    );
    assert!(app.status_is_error());
    assert_eq!(app.project, before);
    std::fs::remove_file(&home.0).expect("removes");
}

#[test]
fn without_a_folder_saving_says_why_and_the_picker_is_as_before() {
    let mut app = App::recording(default_song());
    press(&mut app, "3");
    press(&mut app, "w");
    assert_eq!(prompt(&app), None);
    assert!(status(&app).starts_with("No folder for presets"));
    press(&mut app, "p");
    assert_eq!(own_rows(&app), []);
}

#[test]
fn the_picker_lists_the_user_s_sounds_and_what_is_wrong_with_the_other_files() {
    let home = Home::new();
    let mut app = home.start();
    for name in ["zebra", "Bass"] {
        save_as(&mut app, name);
    }
    home.put("a broken\none.ron", "(format: \"synth-patch\", patch: 3)");
    home.put("future.ron", "(format: \"synth-patch\", version: 9)");
    press(&mut app, "p");
    let row = |name: &str, detail: &str| (name.to_owned(), detail.to_owned());
    assert_eq!(
        own_rows(&app),
        [
            row("Bass", "yours"),
            row("zebra", "yours"),
            row("a broken one.ron", "unreadable"),
            row("future.ron", "newer"),
        ]
    );
    let items = app.view().picker.expect("the picker").items;
    assert_eq!(
        (items[0].as_str(), items[5].as_str()),
        ("Init", "Sub Pluck Bass")
    );
    assert_eq!(items.last().map(String::as_str), Some("Drum Kit"));
    assert_eq!(selected(&app), "Bass");
    // One that cannot be read says why and leaves the picker open.
    let before = app.project.clone();
    for (label, why) in [
        ("a broken one.ron", "a broken one.ron: cannot parse preset"),
        ("future.ron", "future.ron: preset version 9 is newer"),
    ] {
        press(&mut app, "esc");
        pick(&mut app, label);
        press(&mut app, "enter");
        assert!(status(&app).starts_with(why), "{}", status(&app));
        assert_eq!(selected(&app), label);
        for key in ["r", "D"] {
            press(&mut app, key);
            assert!(
                status(&app).starts_with("Change it by hand: /"),
                "{}",
                status(&app)
            );
            assert_eq!(selected(&app), label);
        }
    }
    assert_eq!(app.project, before);
}

#[test]
fn a_file_put_in_the_folder_shows_at_the_next_opening() {
    let home = Home::new();
    let mut app = home.start();
    press(&mut app, "p");
    assert_eq!(own_rows(&app), []);
    press(&mut app, "esc");
    let theirs = Preset {
        patch: PatchSpec {
            name: "Theirs".into(),
            glide_ms: 33.0,
            ..PatchSpec::default()
        },
        effects: Vec::new(),
    };
    home.put("from a friend.RON", &theirs.to_ron());
    choose(&mut app, "Theirs");
    assert_eq!(app.edited_patch_spec().map(|p| p.glide_ms), Some(33.0));
}

/// The effects on the channel, then the sound loaded: a factory one without
/// effects leaves the user's own alone, one of the user's never does.
#[test]
fn a_sound_of_the_user_s_brings_exactly_its_effects() {
    let home = Home::new();
    let mut app = home.start();
    save_as(&mut app, "Dry");
    set_sound(&mut app, |_| {}, &[drive()]);
    save_as(&mut app, "Wet");
    for (name, mine, after, message) in [
        (
            "Dry",
            vec![delay()],
            vec![],
            "Dry: saved without effects, yours removed",
        ),
        ("Dry", vec![drive()], vec![], "Dry: preset effects removed"),
        ("Dry", vec![], vec![], ""),
        (
            "Wet",
            vec![delay()],
            vec![drive()],
            "Wet: with 1 effect, yours replaced",
        ),
        ("Wet", vec![], vec![drive()], "Wet: with 1 effect"),
        (
            "Saw Lead",
            vec![delay()],
            vec![delay()],
            "Saw Lead: your effects stay on",
        ),
        // They are in a file of the user's, so nothing is lost.
        (
            "Saw Lead",
            vec![drive()],
            vec![],
            "Saw Lead: preset effects removed",
        ),
    ] {
        let mut app = home.start();
        set_sound(&mut app, |_| {}, &mine);
        let before = app.project.clone();
        choose(&mut app, name);
        assert_eq!(chain(&app), after, "{name} on {mine:?}");
        assert_eq!(status(&app), message);
        check(&mut app);
        press(&mut app, "u");
        assert_eq!(app.project, before);
    }
}

/// `p` then Enter must not take away effects: the row it starts on is a
/// factory sound even if the user has saved a copy of it.
#[test]
fn the_picker_starts_on_the_factory_sound_before_a_copy_of_it() {
    let home = Home::new();
    home.put("broken.ron", "");
    let mut app = home.start();
    choose(&mut app, "Drum Kit");
    save_as(&mut app, "A Kick");
    set_sound(&mut app, |_| {}, &[delay()]);
    press(&mut app, "p");
    assert_eq!(selected(&app), "Kick");
    press(&mut app, "enter");
    assert_eq!(chain(&app), [delay()]);
    // Also on a pad named as neither.
    press(&mut app, "K");
    choose(&mut app, "Kick");
    press(&mut app, "p");
    assert_eq!(selected(&app), "Kick");
}

#[test]
fn the_mouse_picks_rows_of_the_wide_list_and_answers_no_question() {
    let home = Home::new();
    let mut app = home.start();
    app.set_viewport(Viewport {
        area: CellRect::new(0, 0, 100, 30),
        ..Viewport::default()
    });
    save_as(&mut app, "Bass");
    press(&mut app, "p");
    // The box is 57 wide: this is left of where the narrow one starts.
    let rect = app
        .view()
        .picker
        .expect("the list")
        .geom(app.ui.viewport.area)
        .rect;
    assert_eq!((rect.x, rect.w), (21, 57));
    down(&mut app, (rect.x + 1, rect.y + 1));
    up(&mut app, (rect.x + 1, rect.y + 1));
    assert_eq!(app.view().picker, None);
    assert_eq!(
        app.edited_patch_spec().map(|p| p.name.as_str()),
        Some("Init")
    );

    save_as(&mut app, "Bass");
    let asked = question(&app);
    assert!(asked.is_some());
    for at in [(0, 0), (50, 15), (50, 17)] {
        down(&mut app, at);
        up(&mut app, at);
        assert_eq!(question(&app), asked);
    }
}

#[test]
fn saving_under_the_same_name_is_no_undo_step() {
    let home = Home::new();
    let mut app = home.start();
    save_as(&mut app, "Bass");
    set_sound(&mut app, |p| p.glide_ms = 99.0, &[]);
    save_as(&mut app, "Bass");
    press(&mut app, "y");
    assert_eq!(status(&app), "Saved Bass");
    press(&mut app, "u");
    let sound = app.edited_patch_spec().expect("a sound");
    assert_eq!(sound.name, "Bass");
    assert_ne!(sound.glide_ms, 99.0, "the last change is undone");
}

#[test]
fn renaming_keeps_the_sound_and_shows_it_in_the_picker() {
    let home = Home::new();
    let mut app = home.start();
    save_as(&mut app, "Bass");
    save_as(&mut app, "Other");
    let before = app.project.clone();
    pick(&mut app, "Bass");
    press(&mut app, "r");
    assert_eq!(prompt(&app).as_deref(), Some("Rename to: Bass"));
    for (name, why) in [
        ("other", "you have another sound named other"),
        ("Kick", "Kick is one of the program's own names"),
        ("", "a name is needed"),
    ] {
        answer(&mut app, name);
        assert_eq!(refusal(&app), why);
    }
    answer(&mut app, "Zoom");
    assert_eq!(status(&app), "Renamed to Zoom");
    assert_eq!(selected(&app), "Zoom");
    assert_eq!(home.files(), ["other.ron", "zoom.ron"]);
    assert_eq!(home.read("zoom.ron").patch.name, "Zoom");
    // Only the case.
    press(&mut app, "r");
    answer(&mut app, "ZOOM");
    assert_eq!(selected(&app), "ZOOM");
    assert_eq!(home.files(), ["other.ron", "zoom.ron"]);
    // No change, and leaving it.
    for key in ["enter", "esc"] {
        press(&mut app, "r");
        press(&mut app, key);
        assert_eq!(selected(&app), "ZOOM", "{key}");
    }
    assert_eq!(app.project, before, "the song keeps its copy");
}

#[test]
fn deleting_asks_and_the_picker_stays_at_the_place() {
    let home = Home::new();
    let mut app = home.start();
    for name in ["One", "Two", "Three"] {
        save_as(&mut app, name);
    }
    let before = app.project.clone();
    pick(&mut app, "Three");
    press(&mut app, "D");
    let asked = question(&app).expect("asks");
    assert_eq!(
        (asked.title.as_str(), asked.lines[0].as_str()),
        ("Delete this sound?", "Three")
    );
    // A held D is no answer.
    press(&mut app, "D");
    press(&mut app, "esc");
    assert_eq!(selected(&app), "Three");
    assert_eq!(home.files().len(), 3);
    press(&mut app, "D");
    press(&mut app, "y");
    assert_eq!(status(&app), "Deleted three.ron");
    assert_eq!(selected(&app), "Two", "the next one");
    assert_eq!(home.files(), ["one.ron", "two.ron"]);
    assert_eq!(app.project, before, "the song keeps its copy");
}

#[test]
fn rows_that_are_not_the_user_s_are_neither_renamed_nor_deleted() {
    let home = Home::new();
    let mut app = home.start();
    for label in ["Init", "Saw Lead", "Drum Kit"] {
        pick(&mut app, label);
        for key in ["r", "D"] {
            press(&mut app, key);
            assert!(status(&app).starts_with("Only your own sounds"));
            assert_eq!(selected(&app), label);
        }
        press(&mut app, "esc");
    }
    // The other pickers have no use for the keys.
    press(&mut app, "f");
    press(&mut app, "i");
    app.ui.status = None;
    for key in ["r", "D"] {
        press(&mut app, key);
        assert_eq!((selected(&app).as_str(), status(&app).as_str()), ("EQ", ""));
    }
    press(&mut app, "G");
    assert_eq!(selected(&app), "Tremolo");
    press(&mut app, "home");
    assert_eq!(selected(&app), "EQ");
}

#[test]
fn w_saves_an_effect_while_it_is_tuned_and_the_editor_stays() {
    let home = Home::new();
    let mut app = home.start();
    set_sound(&mut app, |_| {}, &[drive()]);
    for key in ["f", "enter", "l"] {
        press(&mut app, key);
    }
    let editor = |app: &App| app.ui.instrument.channel.editor.is_some();
    assert!(editor(&app));
    let tuned = chain(&app);
    assert_ne!(tuned, [drive()]);
    press(&mut app, "w");
    press(&mut app, "esc");
    assert!(editor(&app), "esc closed the prompt alone");
    save_as(&mut app, "Tuned");
    assert_eq!(status(&app), "Saved Tuned with 1 effect");
    assert_eq!(home.read("tuned.ron").effects, tuned);
    assert!(editor(&app));
}

#[test]
fn w_saves_from_every_page_and_is_a_note_in_piano_mode() {
    let home = Home::new();
    let mut app = home.start();
    for page in ["f", "f", "m"] {
        press(&mut app, page);
        press(&mut app, "w");
        assert!(prompt(&app).is_some(), "{page}");
        press(&mut app, "esc");
    }
    app.dispatch(Action::PianoToggle);
    press(&mut app, "w");
    assert_eq!(prompt(&app), None);
}

#[test]
fn the_hints_name_the_keys_where_they_work() {
    let home = Home::new();
    let mut app = home.start();
    app.set_viewport(Viewport {
        body: CellRect::new(0, 1, 100, 27),
        ..Viewport::default()
    });
    save_as(&mut app, "Bass");
    press(&mut app, "p");
    let hints = app.view().status;
    assert!(hints.contains("r:rename  D:delete"), "{hints}");
    press(&mut app, "k");
    let hints = app.view().status;
    assert!(!hints.contains("rename"), "{hints}");
    press(&mut app, "j");
    press(&mut app, "D");
    let hints = app.view().status;
    assert!(hints.contains("y:yes  n:no"), "{hints}");
}
