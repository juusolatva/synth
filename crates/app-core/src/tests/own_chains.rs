//! The user's own effect chains from the keys (PLAN.md 6.4, M17d): saving the
//! effects of one instrument and putting them on another.

use std::path::PathBuf;

use project::dirty::StripParam;
use project::edit::Edit;
use project::ids::StripId;
use project::model::{EffectKind, InsertModel};
use project::patch::Chain;

use super::kit_ops::choose;
use super::mirror::check;
use super::own_sounds::{
    Home, answer, chain, delay, drive, effect, own_rows, prompt, question, refusal, save_as,
    selected, set_sound,
};
use super::{press, status};
use crate::{App, default_song};

/// The file of a chain.
fn path(home: &Home, file: &str) -> PathBuf {
    let presets = home.path("");
    let folder = presets.parent().expect("the app's folder").join("chains");
    folder.join(file)
}

fn put(home: &Home, file: &str, text: &str) {
    std::fs::create_dir_all(path(home, "")).expect("a folder");
    std::fs::write(path(home, file), text).expect("a file");
}

fn read(home: &Home, file: &str) -> Chain {
    let text = std::fs::read_to_string(path(home, file)).expect(file);
    Chain::from_ron(&text).expect("a chain")
}

/// The program at the Channel page of a sound with these effects.
fn start_with(home: &Home, effects: &[InsertModel]) -> App {
    let mut app = home.start();
    set_sound(&mut app, |_| {}, effects);
    press(&mut app, "f");
    app
}

fn save_chain_as(app: &mut App, name: &str) {
    press(app, "W");
    answer(app, name);
}

fn board() -> Vec<InsertModel> {
    let cabinet = effect(EffectKind::Cabinet, &[("amp", 3.0)]);
    vec![
        drive(),
        InsertModel {
            bypass: true,
            ..cabinet
        },
        delay(),
    ]
}

#[test]
fn a_chain_goes_on_a_pad_of_another_song_in_one_undo_step() {
    let home = Home::new();
    let mut app = start_with(&home, &board());
    let before = app.project.clone();
    press(&mut app, "W");
    assert_eq!(prompt(&app).as_deref(), Some("Save effects as: Init"));
    answer(&mut app, "Board");
    assert_eq!(status(&app), "Saved Board: 3 effects");
    assert_eq!(read(&home, "board.ron").effects, board());
    assert_eq!(home.files(), [""; 0], "no sound was saved");
    assert_eq!(app.project, before, "saving changes nothing in the song");

    let mut app = home.start();
    choose(&mut app, "Drum Kit");
    set_sound(&mut app, |_| {}, &[delay()]);
    let pad = app.edited_patch_spec().expect("a pad").clone();
    let level = Edit::SetStripParam {
        target: StripId::Channel(pad.id),
        param: StripParam::FaderDb,
        value: -7.5,
    };
    assert!(app.edit("Setup", level, None));
    let before = app.project.clone();
    press(&mut app, "f");
    press(&mut app, "P");
    assert_eq!(app.view().picker.expect("the list").title, "Effect chain");
    assert_eq!(own_rows(&app), [("Board".into(), "3 effects".into())]);
    press(&mut app, "enter");
    assert_eq!(status(&app), "Board: with 3 effects, yours replaced");
    assert_eq!(chain(&app), board());
    assert_eq!(app.edited_patch_spec(), Some(&pad));
    let strip = app.project.channels.get(&pad.id);
    assert_eq!(strip.map(|s| s.fader_db), Some(-7.5));
    check(&mut app);
    let after = app.project.clone();
    press(&mut app, "u");
    assert_eq!(app.project, before);
    assert!(status(&app).contains("Effects: Board"), "{}", status(&app));
    press(&mut app, "ctrl-r");
    assert_eq!(app.project, after);
    check(&mut app);
}

#[test]
fn the_message_says_whose_effects_went() {
    let home = Home::new();
    let mut app = start_with(&home, &board());
    save_chain_as(&mut app, "Board");
    save_as(&mut app, "Mine");
    let effects = chain(&app);
    let revision = app.project.clone();
    press(&mut app, "P");
    press(&mut app, "enter");
    assert_eq!(status(&app), "Board: these effects are on already");
    assert_eq!((chain(&app), &app.project), (effects, &revision));
    save_chain_as(&mut app, "Board 2");
    // None, a factory sound's, those of a sound of the user's, their own.
    for (setup, message) in [
        (None, "with 1 effect"),
        (Some("Heavy Guitar"), "with 1 effect"),
        (Some("Mine"), "with 1 effect"),
        (Some(""), "with 1 effect, yours replaced"),
    ] {
        put(
            &home,
            "a.ron",
            &Chain {
                name: "A".into(),
                effects: vec![drive()],
            }
            .to_ron(),
        );
        let mut app = home.start();
        match setup {
            None => {}
            Some("") => set_sound(&mut app, |_| {}, &[delay()]),
            Some(name) => choose(&mut app, name),
        }
        press(&mut app, "f");
        press(&mut app, "P");
        press(&mut app, "g");
        press(&mut app, "enter");
        assert_eq!(status(&app), format!("A: {message}"), "{setup:?}");
        assert_eq!(chain(&app), [drive()]);
    }
}

#[test]
fn what_cannot_be_done_says_why_and_opens_nothing() {
    let home = Home::new();
    let mut app = start_with(&home, &[]);
    press(&mut app, "W");
    assert_eq!(status(&app), "There are no effects to save");
    press(&mut app, "P");
    assert_eq!(
        status(&app),
        "No saved effect chains yet: W saves the effects of this page"
    );
    let mut homeless = App::mirrored(default_song());
    set_sound(&mut homeless, |_| {}, &[drive()]);
    press(&mut homeless, "3");
    press(&mut homeless, "f");
    for key in ["W", "P"] {
        homeless.ui.status = None;
        press(&mut homeless, key);
        assert!(status(&homeless).starts_with("No folder for presets"));
    }
    // The keys are the Channel page's alone.
    press(&mut homeless, "f");
    homeless.ui.status = None;
    for key in ["W", "P"] {
        press(&mut homeless, key);
        assert_eq!(status(&homeless), "", "{key} on the Sound page");
    }
    for app in [app, homeless] {
        assert_eq!((prompt(&app), app.view().picker), (None, None));
    }
}

#[test]
fn w_saves_the_effects_while_one_is_tuned() {
    let home = Home::new();
    let mut app = start_with(&home, &[drive()]);
    for key in ["enter", "l"] {
        press(&mut app, key);
    }
    let tuned = chain(&app);
    assert_ne!(tuned, [drive()]);
    save_chain_as(&mut app, "Tuned");
    assert_eq!(read(&home, "tuned.ron").effects, tuned);
    assert!(app.ui.instrument.channel.editor.is_some(), "it stays open");
}

#[test]
fn a_failed_save_says_so_and_loses_nothing() {
    let home = Home::new();
    let mut app = start_with(&home, &[drive()]);
    save_chain_as(&mut app, "Board");
    // Another program changes the file while the question is open.
    save_chain_as(&mut app, "Board");
    put(&home, "board.ron", "theirs");
    press(&mut app, "y");
    assert!(status(&app).starts_with("Board is not saved: "));
    let kept = std::fs::read(path(&home, "board.ron")).expect("a file");
    assert_eq!(kept, b"theirs");
}

#[test]
fn the_list_starts_on_the_chain_that_is_on() {
    let home = Home::new();
    let mut app = start_with(&home, &[drive()]);
    save_chain_as(&mut app, "A");
    set_sound(&mut app, |_| {}, &[delay()]);
    save_chain_as(&mut app, "B");
    press(&mut app, "P");
    assert_eq!(selected(&app), "B");
    press(&mut app, "g");
    press(&mut app, "enter");
    press(&mut app, "P");
    assert_eq!(selected(&app), "A");
}

#[test]
fn a_used_name_gets_a_number_and_replacing_asks() {
    let home = Home::new();
    let mut app = start_with(&home, &[drive()]);
    // The program's names are free here: no list has both.
    save_chain_as(&mut app, "Init");
    press(&mut app, "W");
    assert_eq!(prompt(&app).as_deref(), Some("Save effects as: Init 2"));
    press(&mut app, "enter");
    press(&mut app, "W");
    assert_eq!(prompt(&app).as_deref(), Some("Save effects as: Init 3"));
    press(&mut app, "esc");
    set_sound(&mut app, |_| {}, &[delay()]);
    save_chain_as(&mut app, "init");
    let asked = question(&app).expect("asks");
    assert_eq!(asked.title, "Replace this effect chain?");
    let file = path(&home, "init.ron").display().to_string();
    assert_eq!(asked.lines[..2], ["Init".to_owned(), file]);
    press(&mut app, "n");
    assert_eq!(prompt(&app).as_deref(), Some("Save effects as: init"));
    assert_eq!(read(&home, "init.ron").effects, [drive()]);
    press(&mut app, "enter");
    press(&mut app, "y");
    assert_eq!(status(&app), "Saved init: 2 effects");
    let saved = read(&home, "init.ron");
    assert_eq!((saved.name.as_str(), saved.effects), ("init", chain(&app)));
}

#[test]
fn the_list_renames_and_deletes_and_goes_with_its_last_chain() {
    let home = Home::new();
    let mut app = start_with(&home, &[drive()]);
    for name in ["One", "Two"] {
        save_chain_as(&mut app, name);
    }
    put(&home, "broken.ron", "no");
    press(&mut app, "P");
    let rows = own_rows(&app)
        .into_iter()
        .map(|(label, detail)| [label, detail]);
    let wanted = [
        ["One", "1 effect"],
        ["Two", "1 effect"],
        ["broken.ron", "unreadable"],
    ];
    assert_eq!(rows.collect::<Vec<_>>(), wanted);
    press(&mut app, "G");
    press(&mut app, "enter");
    assert!(status(&app).starts_with("broken.ron: cannot parse"));
    assert_eq!(selected(&app), "broken.ron", "it stays open");
    press(&mut app, "g");
    press(&mut app, "r");
    answer(&mut app, "two");
    assert_eq!(refusal(&app), "you have another effect chain named two");
    answer(&mut app, "Zoom");
    assert_eq!(status(&app), "Renamed to Zoom");
    assert_eq!(selected(&app), "Zoom");
    assert_eq!(read(&home, "zoom.ron").name, "Zoom");
    press(&mut app, "r");
    press(&mut app, "esc");
    assert_eq!(selected(&app), "Zoom", "back in the list");

    std::fs::remove_file(path(&home, "broken.ron")).expect("removes");
    press(&mut app, "D");
    let asked = question(&app).expect("asks");
    assert_eq!(asked.title, "Delete this effect chain?");
    assert_eq!(asked.lines[2], "Songs that use it keep their copy.");
    assert_eq!(asked.keys, "y delete   n keep");
    press(&mut app, "n");
    assert_eq!(selected(&app), "Zoom");
    for (file, left) in [("zoom.ron", true), ("two.ron", false)] {
        press(&mut app, "D");
        press(&mut app, "y");
        assert_eq!(status(&app), format!("Deleted {file}"));
        assert_eq!(app.view().picker.is_some(), left, "{file}");
    }
    assert_eq!(chain(&app), [drive()], "the song keeps its copy");
}
