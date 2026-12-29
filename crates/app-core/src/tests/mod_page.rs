//! The Instrument screen's Mod page: getting there, its cursor, what the keys
//! change and what it says about a slot.

use engine::Command;
use project::automation::{AutoLane, TrackParam};
use project::ids::{ParamId, synth};
use project::patch::{LfoSync, ModDest, ModSlot, ModSource, PatchSpec, Wave};
use project::patch_param::PatchParamId;

use super::instrument::{on_instrument, type_text};
use super::{cleanup, press, sent, status, temp_path, type_command};
use crate::{App, AutoMark, InstPage, MatrixView, ModField, Screen};

fn keys(app: &mut App, chords: &str) {
    for chord in chords.split_whitespace() {
        press(app, chord);
    }
}

fn on_mod_page() -> App {
    let mut app = on_instrument();
    press(&mut app, "m");
    app
}

fn page(app: &App) -> MatrixView {
    app.view()
        .instrument
        .and_then(|i| i.matrix)
        .expect("the Mod page")
}

fn shown_page(app: &App) -> InstPage {
    app.view().instrument.expect("the Instrument screen").page
}

/// The four texts of slot `slot`, counted from 0.
fn cells(app: &App, slot: usize) -> [String; 4] {
    page(app).slots[slot].cells.clone()
}

/// The patch the page edits, with its first slot set.
fn with_slot(slot: ModSlot, change: impl FnOnce(&mut PatchSpec)) -> App {
    let mut app = on_mod_page();
    app.project.patches[0].mods.0[0] = slot;
    change(&mut app.project.patches[0]);
    app
}

fn wired(to: ModDest, amount: f32) -> ModSlot {
    ModSlot {
        from: ModSource::Lfo1,
        to,
        amount,
        via: ModSource::Off,
    }
}

#[test]
fn m_and_f_turn_the_three_pages() {
    use InstPage::{Channel, Mod, Sound};
    let mut app = on_instrument();
    for (chord, to) in [
        ("m", Mod),
        ("m", Sound),
        ("f", Channel),
        ("m", Channel),
        ("f", Sound),
        ("m", Mod),
        ("f", Channel),
        ("f", Sound),
    ] {
        press(&mut app, chord);
        assert_eq!(shown_page(&app), to, "after {chord}");
    }
    keys(&mut app, "m 1 3");
    assert_eq!(shown_page(&app), Mod, "kept over another screen");
    press(&mut app, "1");
    assert_eq!(app.ui.screen, Screen::Arrangement);
    keys(&mut app, "3");
    press(&mut app, "?");
    let help = app.view().help.expect("help");
    for scope in [crate::Scope::Matrix, crate::Scope::Instrument] {
        assert!(help.groups.iter().any(|g| g.scope == scope), "{scope:?}");
    }
}

#[test]
fn the_cursor_stays_inside_the_table_and_leaves_the_sound_list_alone() {
    let mut app = on_instrument();
    keys(&mut app, "j j j");
    let (row, first) = (app.ui.instrument.row, app.ui.instrument.first);
    press(&mut app, "m");
    let at = |app: &App| {
        let cell = page(app).selected;
        (cell.slot, cell.field)
    };
    assert_eq!(at(&app), (0, ModField::From));
    keys(&mut app, "k [");
    assert_eq!(at(&app), (0, ModField::From));
    keys(&mut app, &"j ".repeat(12));
    keys(&mut app, &"] ".repeat(6));
    assert_eq!(at(&app), (7, ModField::Via));
    keys(&mut app, "up [ down");
    assert_eq!(at(&app), (7, ModField::Amount));
    keys(&mut app, "ctrl-e ctrl-e ctrl-y");
    assert_eq!(
        (app.ui.instrument.row, app.ui.instrument.first),
        (row, first)
    );
}

#[test]
fn the_keys_change_the_cell_as_on_the_sound_page_and_undo_takes_it_back() {
    let mut app = on_mod_page();
    let before = app.project.patches[0].clone();
    keys(&mut app, "l ] l l l l l ] l L ] l");
    assert_eq!(cells(&app, 0), ["LFO 1", "Cutoff", "5.5 %", "LFO 1"]);
    let id = ParamId(u32::from(synth::mod_slot(0, synth::ModField::Amount)));
    let told = sent(&app).iter().any(
        |c| matches!(c, Command::SetParam { id: got, .. } if got.0 & u32::from(synth::INDEX_MASK) == id.0),
    );
    assert!(told, "the engine hears the amount");
    // From, To, Amount and Via are one step each.
    keys(&mut app, "u u u u");
    assert_eq!(app.project.patches[0], before);
    keys(&mut app, "ctrl-r ctrl-r ctrl-r ctrl-r");
    assert_eq!(cells(&app, 0), ["LFO 1", "Cutoff", "5.5 %", "LFO 1"]);
    press(&mut app, "0");
    assert_eq!(cells(&app, 0)[3], "-");
    keys(&mut app, "[ H");
    assert_eq!(cells(&app, 0)[2], "5.0 %");
}

#[test]
fn a_percent_is_typed_for_an_amount() {
    let mut app = on_mod_page();
    keys(&mut app, "j ] ] enter");
    type_text(&mut app, "-40");
    let prompt = app.view().instrument.unwrap().entry.expect("a prompt");
    assert_eq!(prompt, "Mod 2 amount (%)> -40");
    press(&mut app, "enter");
    assert_eq!(cells(&app, 1)[2], "-40.0 %");
    assert_eq!(app.project.patches[0].mods.0[1].amount, -0.4);
    press(&mut app, "enter");
    type_text(&mut app, "250");
    press(&mut app, "enter");
    assert_eq!(cells(&app, 1)[2], "100.0 %");
}

#[test]
fn the_piano_keys_leave_the_arrows_and_brackets_to_the_table() {
    let mut app = on_instrument();
    keys(&mut app, "ctrl-k m");
    assert_eq!(shown_page(&app), InstPage::Mod);
    keys(&mut app, "down ] right ] right");
    let cell = page(&app).selected;
    assert_eq!((cell.slot, cell.field), (1, ModField::Amount));
    assert_eq!(cells(&app, 1)[1..3], ["Pitch", "5.0 %"]);
    // The letters play: they move nothing.
    keys(&mut app, "j k h l");
    assert_eq!(page(&app).selected, cell);
    assert_eq!(cells(&app, 1)[2], "5.0 %");
}

#[test]
fn the_sentence_says_what_the_slot_does_in_the_destination_units() {
    for (to, amount, moves) in [
        (ModDest::Cutoff, 0.25, "Cutoff by up to 1.25 octaves"),
        (ModDest::Pitch, -0.1, "Pitch by up to -1.20 semitones"),
        (
            ModDest::Osc2Pitch,
            1.0,
            "Osc 2 pitch by up to 12.00 semitones",
        ),
        (
            ModDest::Osc3Pitch,
            -0.5,
            "Osc 3 pitch by up to -6.00 semitones",
        ),
        (ModDest::PulseWidth, 0.5, "Pulse width by up to 20.0 %"),
        (ModDest::Resonance, 0.3, "Resonance by up to 30.0 %"),
        (ModDest::Pan, -1.0, "Pan by up to -100.0 %"),
        (ModDest::Lfo2Rate, 0.5, "LFO 2 rate by up to 2.00 octaves"),
    ] {
        let app = with_slot(wired(to, amount), |_| {});
        assert_eq!(page(&app).sentence, format!("Slot 1: LFO 1 moves {moves}."));
    }
    let slot = ModSlot {
        via: ModSource::Velocity,
        ..wired(ModDest::Volume, 0.0)
    };
    let app = with_slot(slot, |_| {});
    assert_eq!(
        page(&app).sentence,
        "Slot 1: LFO 1 moves Volume by up to 0.0 %, scaled by Velocity: \
         turn the amount up to hear it."
    );
}

#[test]
fn a_slot_that_is_not_wired_says_how_to_fill_it() {
    let mut app = on_mod_page();
    let says = |app: &App| page(app).sentence;
    assert!(says(&app).starts_with("Slot 1 is empty: choose a source"));
    press(&mut app, "l");
    assert_eq!(
        says(&app),
        "Slot 1 does nothing until it has a destination under To."
    );
    // Choosing a source sets nothing else.
    assert_eq!(cells(&app, 0), ["LFO 1", "-", "0.0 %", "-"]);
    keys(&mut app, "h ] l");
    assert_eq!(
        says(&app),
        "Slot 1 does nothing until it has a source under From."
    );
    keys(&mut app, "j");
    assert!(says(&app).starts_with("Slot 2 is empty"));
}

#[test]
fn a_destination_that_does_nothing_says_why() {
    let reason = |to, change: fn(&mut PatchSpec)| page(&with_slot(wired(to, 0.5), change)).reason;
    let synced = |p: &mut PatchSpec| {
        p.lfo.sync = LfoSync::N1_4;
        p.lfo2.sync = LfoSync::N1_8;
    };
    let vibrato = |p: &mut PatchSpec| p.routing.lfo_to_pitch_semis = 0.2;
    assert_eq!(reason(ModDest::Lfo1Rate, vibrato), None);
    assert_eq!(
        reason(ModDest::Lfo1Rate, synced).unwrap(),
        "LFO 1 rate has no effect while LFO 1 is synced"
    );
    assert_eq!(
        reason(ModDest::Lfo2Rate, synced).unwrap(),
        "LFO 2 rate has no effect while LFO 2 is synced"
    );
    let two = |p: &mut PatchSpec| p.oscs.truncate(2);
    assert_eq!(
        reason(ModDest::Osc3Pitch, two).unwrap(),
        "the patch has no oscillator 3"
    );
    assert_eq!(
        reason(ModDest::Osc3Level, two).unwrap(),
        "the patch has no oscillator 3"
    );
    assert_eq!(
        reason(ModDest::Osc1Pitch, |p| p.oscs[0].level = 0.0).unwrap(),
        "oscillator 1 has level 0, so its pitch is not heard"
    );
    assert_eq!(
        reason(ModDest::Osc2Pitch, |p| p.oscs[1].level = 0.0).unwrap(),
        "oscillator 2 has level 0, so its pitch is not heard"
    );
    // Nothing raises oscillator 2, but this slot is about its level.
    let lowered = ModSlot {
        from: ModSource::AmpEnv,
        ..wired(ModDest::Osc2Level, -0.5)
    };
    let app = with_slot(lowered, |p| p.oscs[1].level = 0.0);
    assert_eq!(page(&app).reason, None);
    let silent = |p: &mut PatchSpec| p.oscs.iter_mut().for_each(|o| o.level = 0.0);
    assert_eq!(
        reason(ModDest::Pitch, silent).unwrap(),
        "no oscillator sounds, so the pitch is not heard"
    );
    assert_eq!(reason(ModDest::Pitch, |_| {}), None);
    // A slot that moves the level makes the pitch heard.
    let raised = |p: &mut PatchSpec| {
        p.oscs[1].level = 0.0;
        p.mods.0[1] = wired(ModDest::Osc2Level, 0.5);
    };
    assert_eq!(reason(ModDest::Osc2Pitch, raised), None);
    let no_square = |p: &mut PatchSpec| p.oscs.iter_mut().for_each(|o| o.wave = Wave::Saw);
    assert!(
        reason(ModDest::PulseWidth, no_square)
            .unwrap()
            .contains("square")
    );
    let silent_square = |p: &mut PatchSpec| {
        p.oscs.iter_mut().for_each(|o| o.wave = Wave::Saw);
        (p.oscs[1].wave, p.oscs[1].level) = (Wave::Square, 0.0);
    };
    assert!(reason(ModDest::PulseWidth, silent_square).is_some());
    assert_eq!(reason(ModDest::PulseWidth, |_| {}), None);
}

#[test]
fn the_rate_of_an_lfo_that_nothing_uses_says_so() {
    use ModSource::{Lfo1, Lfo2, Velocity};
    let from_velocity = |to| ModSlot {
        from: Velocity,
        ..wired(to, 0.5)
    };
    let reason = |to, second: ModSlot| {
        let set = |p: &mut PatchSpec| p.mods.0[1] = second;
        page(&with_slot(from_velocity(to), set)).reason
    };
    let unused = |n: u8| Some(format!("nothing uses LFO {n}, so its rate is not heard"));
    let cutoff = |from, via| ModSlot {
        from,
        via,
        ..wired(ModDest::Cutoff, 0.5)
    };
    for (n, lfo, rate) in [(1, Lfo1, ModDest::Lfo1Rate), (2, Lfo2, ModDest::Lfo2Rate)] {
        assert_eq!(reason(rate, ModSlot::default()), unused(n));
        assert_eq!(reason(rate, cutoff(lfo, ModSource::Off)), None);
        assert_eq!(reason(rate, cutoff(Velocity, lfo)), None);
        // Moving its own rate is no use, nor is a slot without a destination.
        let own = ModSlot {
            from: lfo,
            ..wired(rate, 0.5)
        };
        assert_eq!(reason(rate, own), unused(n));
        let to_nothing = ModSlot {
            from: lfo,
            ..wired(ModDest::Off, 0.5)
        };
        assert_eq!(reason(rate, to_nothing), unused(n));
        // An amount of zero uses the LFO only while a lane may move it.
        let still = ModSlot {
            amount: 0.0,
            ..cutoff(lfo, ModSource::Off)
        };
        assert_eq!(reason(rate, still), unused(n));
        let mut app = with_slot(from_velocity(rate), |p| p.mods.0[1] = still);
        add_lane(&mut app, synth::mod_slot(1, synth::ModField::Amount));
        assert_eq!(page(&app).reason, None);
    }
}

/// Puts an unmuted lane on the patch row `id`.
fn add_lane(app: &mut App, id: u16) {
    let param = PatchParamId(id);
    let target = TrackParam::Sound { pad: None, param };
    let lanes = &mut app.project.tracks[0].automation;
    lanes.insert(target, AutoLane::default());
}

/// Why `slot` is not heard with a lane on the patch row `id`.
fn reason_with_lane(slot: ModSlot, id: u16, change: fn(&mut PatchSpec)) -> Option<String> {
    let mut app = with_slot(slot, change);
    add_lane(&mut app, id);
    page(&app).reason
}

#[test]
fn a_lane_on_a_wave_a_sync_or_a_routing_may_make_a_slot_heard() {
    let width = wired(ModDest::PulseWidth, 0.5);
    let saws = |p: &mut PatchSpec| p.oscs.iter_mut().for_each(|o| o.wave = Wave::Saw);
    let wave = synth::osc(0, synth::OSC_WAVE);
    assert_eq!(reason_with_lane(width, wave, saws), None);
    let rate = wired(ModDest::Lfo1Rate, 0.5);
    let synced = |p: &mut PatchSpec| {
        p.lfo.sync = LfoSync::N1_4;
        p.routing.lfo_to_amp = 0.5;
    };
    assert_eq!(reason_with_lane(rate, synth::LFO_SYNC, synced), None);
    assert_eq!(reason_with_lane(rate, synth::LFO_TO_AMP, |_| {}), None);
    assert!(reason_with_lane(rate, synth::PAN, |_| {}).is_some());
}

#[test]
fn the_fixed_routings_that_are_on_are_listed() {
    let mut app = on_mod_page();
    assert_eq!(
        page(&app).always_on.unwrap(),
        [
            "Filter env moves Cutoff by 2.00 oct",
            "Velocity moves Cutoff by 1.00 oct"
        ]
    );
    let routing = &mut app.project.patches[0].routing;
    routing.filter_env_oct = 0.0;
    routing.vel_to_cutoff_oct = 0.0;
    assert_eq!(page(&app).always_on, Some(Vec::new()));
    let routing = &mut app.project.patches[0].routing;
    routing.filter_env_oct = 1.0;
    routing.lfo_to_pitch_semis = 2.0;
    routing.lfo_to_cutoff_oct = 3.0;
    routing.lfo_to_amp = 0.5;
    routing.lfo_to_pw = 0.25;
    routing.vel_to_cutoff_oct = 4.0;
    // As the Sound page's MOD section writes them.
    assert_eq!(
        page(&app).always_on.unwrap(),
        [
            "Filter env moves Cutoff by 1.00 oct",
            "LFO 1 moves Pitch by 2.0 st",
            "LFO 1 moves Cutoff by 3.00 oct",
            "LFO 1 moves Volume by 0.50",
            "LFO 1 moves Pulse width by 0.25",
            "Velocity moves Cutoff by 4.00 oct"
        ]
    );
}

#[test]
fn a_level_slot_counts_only_when_it_can_raise_a_silent_oscillator() {
    use ModSource::{FilterEnv, Key, Lfo1, Lfo2, Off, Velocity};
    for (from, amount, via, heard) in [
        (Lfo1, 0.5, Off, true),
        (Lfo1, 0.0, Off, false),
        (Off, 0.5, Off, false),
        // Below zero takes a source that swings both ways to add anything.
        (Lfo1, -0.5, Off, true),
        (Key, -0.5, Off, true),
        (FilterEnv, -0.5, Off, false),
        (FilterEnv, -0.5, Velocity, false),
        (FilterEnv, -0.5, Lfo2, true),
        (Lfo1, -0.5, Lfo2, true),
        // A source scaled by itself is never below zero.
        (Lfo1, -0.5, Lfo1, false),
        (Key, -0.5, Key, false),
        (Lfo1, 0.5, Lfo1, true),
        (Velocity, 0.5, Off, true),
    ] {
        let level = ModSlot {
            from,
            to: ModDest::Osc2Level,
            amount,
            via,
        };
        let app = with_slot(wired(ModDest::Osc2Pitch, 0.5), |p| {
            p.oscs[1].level = 0.0;
            p.mods.0[1] = level;
        });
        assert_eq!(page(&app).reason.is_none(), heard, "{level:?}");
    }
}

#[test]
fn a_level_slot_does_not_make_the_pitch_of_a_missing_oscillator_heard() {
    for amount in [0.0, 0.5, -0.5] {
        let app = with_slot(wired(ModDest::Osc3Pitch, 0.5), |p| {
            p.oscs.truncate(2);
            p.mods.0[1] = wired(ModDest::Osc3Level, amount);
        });
        assert_eq!(
            page(&app).reason.as_deref(),
            Some("the patch has no oscillator 3")
        );
    }
}

/// Turns every lane of the first track off.
fn mute_lanes(app: &mut App) {
    for lane in app.project.tracks[0].automation.values_mut() {
        lane.muted = true;
    }
}

#[test]
fn a_lane_counts_only_while_it_is_on() {
    let mut app = on_mod_page();
    app.project.patches[0].oscs[1].level = 0.0;
    app.project.patches[0].mods.0[0] = wired(ModDest::Osc2Pitch, 0.5);
    app.project.patches[0].mods.0[1] = wired(ModDest::Osc2Level, 0.0);
    assert!(page(&app).reason.is_some());
    // A lane on the second slot's amount may turn it up.
    keys(&mut app, "j ] ] A 3 k");
    assert_eq!(page(&app).reason, None);
    keys(&mut app, "j");
    assert!(page(&app).sentence.ends_with("The amount is automated."));
    mute_lanes(&mut app);
    assert_eq!(page(&app).slots[1].mark, Some(AutoMark::Off));
    assert!(
        page(&app)
            .sentence
            .ends_with("turn the amount up to hear it.")
    );
    keys(&mut app, "k");
    assert!(page(&app).reason.is_some());
}

#[test]
fn a_lane_on_the_level_makes_the_oscillator_heard() {
    let mut app = on_instrument();
    app.project.patches[0].oscs[1].level = 0.0;
    app.project.patches[0].mods.0[0] = wired(ModDest::Osc2Pitch, 0.5);
    for _ in 0..80 {
        let view = app.view().instrument.unwrap();
        if view.rows[view.selected].label == "Osc 2 Level" {
            break;
        }
        press(&mut app, "j");
    }
    keys(&mut app, "A 3 m");
    assert_eq!(page(&app).reason, None);
    mute_lanes(&mut app);
    assert!(page(&app).reason.is_some());
}

#[test]
fn only_an_amount_gets_a_lane_and_is_marked() {
    let mut app = on_mod_page();
    keys(&mut app, "l ] l A");
    assert_eq!(app.ui.screen, Screen::Instrument);
    assert_eq!(
        status(&app),
        "Only the amount of a mod slot can be automated"
    );
    assert!(!app.project.tracks[0].has_lanes());
    keys(&mut app, "] A");
    assert_eq!(app.ui.screen, Screen::Arrangement);
    assert!(app.project.tracks[0].has_lanes());
    press(&mut app, "3");
    let view = page(&app);
    assert_eq!(view.slots[0].mark, Some(AutoMark::On));
    assert_eq!(view.slots[1].mark, None);
    assert!(
        view.sentence.ends_with(". The amount is automated."),
        "{}",
        view.sentence
    );
}

#[test]
fn each_drum_pad_has_its_own_slots() {
    let mut app = on_instrument();
    keys(&mut app, "p");
    keys(&mut app, &"j ".repeat(40));
    keys(&mut app, "enter m ] ] l");
    assert_eq!(cells(&app, 0)[2], "5.0 %");
    let pad = app.ui.roll.cursor_pitch;
    // Two pads up: the pad in between, the snare, comes with slots of its own.
    keys(&mut app, "K K");
    assert_ne!(app.ui.roll.cursor_pitch, pad);
    assert_eq!(cells(&app, 0)[2], "0.0 %", "that pad's own");
    assert_eq!(
        page(&app).selected.field,
        ModField::Amount,
        "the cursor stays"
    );
    keys(&mut app, "J J");
    assert_eq!(cells(&app, 0)[2], "5.0 %");
    press(&mut app, "u");
    assert_eq!(cells(&app, 0)[2], "0.0 %");
}

#[test]
fn another_sound_or_song_shows_its_own_slots() {
    let path = temp_path("mod-page");
    let mut app = on_mod_page();
    keys(&mut app, "l");
    type_command(&mut app, &format!("w {}", path.display()));
    keys(&mut app, "p j enter");
    assert_eq!(cells(&app, 0)[0], "-", "a loaded patch");
    press(&mut app, "u");
    assert_eq!(cells(&app, 0)[0], "LFO 1");
    keys(&mut app, "h");
    type_command(&mut app, &format!("e! {}", path.display()));
    keys(&mut app, "3");
    assert_eq!(shown_page(&app), InstPage::Sound, "a new song starts there");
    press(&mut app, "m");
    assert_eq!(cells(&app, 0)[0], "LFO 1", "{}", status(&app));
    cleanup(&path);
}

/// The open picker's title, names and cursor.
fn picker(app: &App) -> (&'static str, Vec<String>, usize) {
    let picker = app.view().picker.expect("a picker");
    (picker.title, picker.items, picker.selected)
}

#[test]
fn enter_on_a_name_picks_it_from_a_list() {
    let mut app = on_mod_page();
    press(&mut app, "enter");
    let (title, items, at) = picker(&app);
    assert_eq!((title, at), ("From", 0));
    assert_eq!(items[..3], ["-", "LFO 1", "LFO 2"]);
    keys(&mut app, "j j enter");
    assert!(app.view().picker.is_none());
    assert_eq!(cells(&app, 0)[0], "LFO 2");
    assert_eq!(app.history.undo_label(), Some("Mod 1 from LFO 2"));
    keys(&mut app, "j ] enter");
    let (title, items, _) = picker(&app);
    assert_eq!((title, items[2].as_str()), ("To", "Osc 1 pitch"));
    keys(&mut app, "j j enter ] ] enter j enter");
    assert_eq!(cells(&app, 1), ["-", "Osc 1 pitch", "0.0 %", "LFO 1"]);
    // The list opens on what the cell holds, and closing it changes nothing.
    press(&mut app, "enter");
    assert_eq!((picker(&app).0, picker(&app).2), ("Scaled by", 1));
    let before = app.project.clone();
    keys(&mut app, "j esc");
    assert!(app.view().picker.is_none());
    assert_eq!(app.project, before);
    keys(&mut app, "u u u");
    assert_eq!(cells(&app, 0)[0], "-");
    assert_eq!(cells(&app, 1), ["-", "-", "0.0 %", "-"]);
}

#[test]
fn x_backspace_and_delete_empty_the_slot_in_one_step() {
    let full = ModSlot {
        via: ModSource::Velocity,
        ..wired(ModDest::Cutoff, 0.5)
    };
    for chord in ["x", "backspace", "delete"] {
        let mut app = on_mod_page();
        keys(&mut app, "j");
        app.project.patches[0].mods.0[0] = full;
        app.project.patches[0].mods.0[1] = full;
        let before = app.project.clone();
        press(&mut app, chord);
        assert_eq!(app.project.patches[0].mods.0[1], ModSlot::default());
        assert_eq!(app.project.patches[0].mods.0[0], full, "the others stay");
        assert_eq!(app.history.undo_label(), Some("Clear mod slot 2"));
        assert!(!sent(&app).is_empty(), "the engine hears it");
        let steps = app.history.undo_len();
        press(&mut app, chord);
        assert_eq!(app.history.undo_len(), steps, "an empty slot makes no step");
        press(&mut app, "u");
        assert_eq!(app.project, before);
    }
}

#[test]
fn clearing_keeps_the_lane_of_the_amount() {
    let mut app = on_mod_page();
    keys(&mut app, "l ] ] A 3 x");
    assert_eq!(cells(&app, 0)[0], "-");
    assert!(app.project.tracks[0].has_lanes());
    assert_eq!(page(&app).slots[0].mark, Some(AutoMark::On));
    // However much of the slot is wired again, the lane is still said.
    for (chords, start) in [
        ("", "Slot 1 is empty: choose"),
        ("[ [ l", "Slot 1 does nothing until it has a destination"),
        ("h ] l", "Slot 1 does nothing until it has a source"),
    ] {
        keys(&mut app, chords);
        let says = page(&app).sentence;
        assert!(says.starts_with(start), "{says}");
        assert!(says.ends_with(". The amount is automated."), "{says}");
    }
}

#[test]
fn in_piano_mode_x_shifts_the_octave_and_backspace_clears() {
    let mut app = on_mod_page();
    keys(&mut app, "l ctrl-k x");
    assert_eq!(cells(&app, 0)[0], "LFO 1");
    press(&mut app, "backspace");
    assert_eq!(cells(&app, 0)[0], "-");
}
