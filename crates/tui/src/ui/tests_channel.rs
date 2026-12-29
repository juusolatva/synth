//! The Channel page and its effect editor rendered into a `TestBackend`.

use super::tests::{assert_named_colours, assert_shows, render_buffer, render_view, rows};
use super::{MIN_HEIGHT, MIN_WIDTH, viewport};
use app_core::{Action, App, KeyChord};
use ratatui::layout::Rect;
use ratatui::style::Modifier;

const SIZES: [(u16, u16); 2] = [(MIN_WIDTH, MIN_HEIGHT), (120, 36)];

fn keys(app: &mut App, chords: &str) {
    for chord in chords.split_whitespace() {
        app.dispatch_key(chord.parse::<KeyChord>().unwrap());
    }
}

fn sized(app: &mut App, (w, h): (u16, u16)) -> String {
    app.set_viewport(viewport(Rect::new(0, 0, w, h)));
    render_view(&app.view(), w, h)
}

fn synth() -> App {
    let mut app = App::new();
    app.dispatch(Action::ScreenInstrument);
    app
}

/// The Snare of a new drum track, on its Channel page.
fn snare() -> App {
    let mut app = App::new();
    app.dispatch(Action::PickerOpen);
    for _ in 0..40 {
        app.dispatch(Action::PickerDown);
    }
    app.dispatch(Action::PickerConfirm);
    app.dispatch(Action::ScreenInstrument);
    keys(&mut app, "J J J J K f");
    app
}

/// A snare with a compressor, a bypassed EQ and a send, muted.
fn full_snare() -> App {
    let mut app = snare();
    keys(&mut app, "i j j enter i enter b R S enter m");
    // The status message would push hints off the line.
    app.tick(60_000);
    app
}

/// The column of the first bar cell in the line holding `label`.
fn bar_column(out: &str, label: &str) -> usize {
    let line = out.lines().find(|l| l.contains(label)).expect(label);
    line.chars()
        .take(46)
        .position(|c| c == '\u{2588}' || c == '\u{2591}')
        .expect("a bar")
}

#[test]
fn a_full_pad_page_shows_every_row_with_aligned_bars() {
    for size in SIZES {
        let out = sized(&mut full_snare(), size);
        assert_shows(
            &out,
            &[
                "pad Snare  muted  2 effects  (note 38, 2 of 6)  kit Basic Kit",
                "  Sound   Mod  [Channel*] ",
                "LEVEL",
                "Level after effects      0.0 dB",
                "Pan after effects             C",
                "Mute                         on",
                "Choke group                none",
                "cuts off no other pad",
                "EFFECTS  2 of 4",
                "1 Compressor                 on          x",
                "2 EQ                   bypassed          x",
                "+ add effect                (i)",
                "SENDS",
                "Reverb 1       post    -12.0 dB",
                "+ add send                  (S)",
                "FILTER",
            ],
        );
        let columns = ["Level after", "Pan after", "Reverb 1       post"];
        let columns = columns.map(|label| bar_column(&out, label));
        assert_eq!(columns, [columns[0]; 3], "{out}");
    }
}

/// Puts the edited pad in group 1, the hi-hats' own.
fn join_the_hats(app: &mut App) {
    keys(app, "k k k k k k k k j j j l");
}

#[test]
fn a_shared_choke_group_is_named_within_the_list() {
    for size in SIZES {
        let mut app = snare();
        join_the_hats(&mut app);
        let out = sized(&mut app, size);
        assert_shows(
            &out,
            &[
                "Choke group                   1",
                "cuts and is cut by Closed Hi-hat and 1 more",
            ],
        );
        keys(&mut app, "l");
        assert_shows(&sized(&mut app, size), &["no other pad is in group 2"]);
    }
}

#[test]
fn the_focus_is_reversed_on_every_row() {
    let mut app = full_snare();
    app.set_viewport(viewport(Rect::new(0, 0, MIN_WIDTH, MIN_HEIGHT)));
    keys(&mut app, "k k k k k k k k");
    let mut seen = Vec::new();
    for _ in 0..9 {
        let buf = render_buffer(&app.view(), MIN_WIDTH, MIN_HEIGHT);
        assert_named_colours(&buf);
        let focused: Vec<String> = (0..MIN_HEIGHT - 1)
            .filter(|&y| buf[(1, y)].modifier.contains(Modifier::REVERSED))
            .map(|y| rows(&buf)[usize::from(y)].chars().take(20).collect())
            .collect();
        assert_eq!(focused.len(), 1, "one focused row: {focused:?}");
        seen.push(focused[0].clone());
        keys(&mut app, "j");
    }
    seen.dedup();
    assert_eq!(seen.len(), 9, "{seen:?}");
}

#[test]
fn the_editor_covers_the_plots_and_keeps_the_list() {
    for size in SIZES {
        let mut app = full_snare();
        keys(&mut app, "k k k k k k k k j j j j e");
        let out = sized(&mut app, size);
        assert_shows(
            &out,
            &[
                " Snare \u{b7} 1 Compressor ",
                "state                        on",
                "Threshold",
                ">1 Compressor",
                "Level after effects",
                "a:audition",
            ],
        );
        assert!(!out.contains("FILTER"), "{out}");
        keys(&mut app, "j enter 4");
        let out = sized(&mut app, size);
        assert_shows(&out, &["Ratio (ratio)> 4_"]);
    }
}

#[test]
fn a_new_pad_and_a_synth_show_their_short_pages() {
    for size in SIZES {
        let out = sized(&mut snare(), size);
        assert_shows(
            &out,
            &[
                "  Sound   Mod  [Channel] ",
                "EFFECTS  0 of 4",
                "no return: R makes one with a reverb",
            ],
        );
        let mut app = synth();
        keys(&mut app, "f");
        let out = sized(&mut app, size);
        assert_shows(
            &out,
            &[
                "EFFECTS  0 of 4",
                "+ add effect                (i)",
                "Level, pan and sends of a synth are on",
                "the Mixer (4).",
            ],
        );
        assert!(
            !out.contains("SENDS") && !out.contains("Level after"),
            "{out}"
        );
    }
}

#[test]
fn every_page_fits_its_hints_on_100_columns() {
    let check = |app: &mut App, hints: &str| {
        let out = sized(app, (MIN_WIDTH, MIN_HEIGHT));
        let status = out.lines().last().unwrap().trim_end();
        let line = format!("Inst    {hints}  ?:help  q:quit");
        assert!(status.ends_with(&line), "{status}");
    };
    let mut app = synth();
    check(
        &mut app,
        "f:channel  m:mod  j/k:row  h/l:change  enter:type value  a:play note",
    );
    keys(&mut app, "m");
    check(
        &mut app,
        "m:sound  j/k:slot  [/]:column  h/l:change  enter:pick/type  x:clear",
    );
    keys(&mut app, "m");
    keys(&mut app, "f");
    check(
        &mut app,
        "f:sound  i:add effect  enter:edit  b:bypass  a:play note",
    );
    let mut app = snare();
    check(
        &mut app,
        "f:sound  K/J:pad  h/l:change  i:add effect  a:audition  m:mute",
    );
    keys(&mut app, "f");
    check(
        &mut app,
        "f:channel  m:mod  K/J:pad  j/k:row  h/l:change  a:audition  p:sound",
    );
    keys(&mut app, "m");
    check(
        &mut app,
        "m:sound  K/J:pad  j/k:slot  [/]:column  h/l:change  a:audition",
    );
    keys(&mut app, "m");
    keys(&mut app, "f i enter e");
    app.tick(60_000);
    check(
        &mut app,
        "j/k:row  h/l:change  b:bypass  a:audition  e:close  w:save sound",
    );
}

#[test]
fn the_instrument_help_fits_100x30_in_every_state() {
    let mut synth_page = synth();
    keys(&mut synth_page, "f");
    let mut editor = full_snare();
    keys(&mut editor, "k k e");
    let mut mod_page = synth();
    keys(&mut mod_page, "m");
    for mut app in [synth(), mod_page, synth_page, snare(), editor] {
        keys(&mut app, "?");
        let out = sized(&mut app, (MIN_WIDTH, MIN_HEIGHT));
        let help = app.view().help.expect("help is open");
        assert!(help.total <= help.rows, "{} rows\n{out}", help.total);
        assert_shows(&out, &["global", "mouse"]);
    }
}

#[test]
fn a_muted_pad_is_dimmed_in_the_drum_grid() {
    let mut app = full_snare();
    keys(&mut app, "2");
    app.set_viewport(viewport(Rect::new(0, 0, MIN_WIDTH, MIN_HEIGHT)));
    let buf = render_buffer(&app.view(), MIN_WIDTH, MIN_HEIGHT);
    let dimmed = |label: &str| {
        let y = rows(&buf).iter().position(|r| r.contains(label)).unwrap();
        let cell = &buf[(1, u16::try_from(y).unwrap())];
        cell.modifier.contains(Modifier::DIM)
    };
    assert!(dimmed("Snare"));
    assert!(!dimmed("Kick"));
}
