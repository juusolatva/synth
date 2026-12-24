//! A song with instrument channels, without any channel UI (M13b): saved and
//! loaded, played live and rendered offline it sounds the same, and so it does
//! after the audio device is rebuilt.

use engine::offline::{RenderOptions, VecSink, render_project};
use engine::{Engine, EngineConfig};
use project::edit::Edit;
use project::ids::{ReturnId, Slot, StripId};
use project::model::{
    EffectKind, InsertModel, InstrumentRef, Note, Project, ReturnModel, SendModel,
};

use super::translate_kit::{add_basic_kit, set_instrument};
use super::{cleanup, note, press, render, running, temp_path, type_command};
use crate::{App, default_song, load_song};

/// Well inside the pattern, so the live loop never comes round.
const FRAMES: usize = 96_000;

fn apply(app: &mut App, edit: Edit) {
    assert!(app.edit("test", edit, None), "{:?}", app.ui.status);
}

/// A kick and a snare; the snare is compressed, turned down and sent to a
/// reverb.
fn drum_song() -> Project {
    let mut app = App::with_project(default_song(), None);
    let (mut edits, kit) = add_basic_kit(&mut app);
    edits.push(set_instrument(&app, 0, InstrumentRef::DrumKit(kit)));
    apply(&mut app, Edit::Group(edits));
    let pads = &app.project.kit(kit).expect("the kit").pads;
    let (kick, snare) = (pads[0].note, pads[1].note);
    let snare_patch = pads[1].patch();
    let pattern = app.project.patterns[0].id;
    for (id, (tick, pitch)) in [(0, kick), (960, snare), (1920, kick), (2880, snare)]
        .into_iter()
        .enumerate()
    {
        let note: Note = note(1000 + id as u64, tick, 240, pitch);
        apply(&mut app, Edit::AddNote { pattern, note });
    }
    let reverb = InsertModel {
        kind: EffectKind::Reverb,
        ..InsertModel::default()
    };
    let mut ret = ReturnModel {
        id: ReturnId(900),
        name: "Reverb".into(),
        slot: Slot(0),
        ..ReturnModel::default()
    };
    ret.strip.inserts.push(reverb);
    apply(&mut app, Edit::AddReturn { index: 0, ret });
    let target = StripId::Channel(snare_patch);
    let insert = InsertModel {
        kind: EffectKind::Compressor,
        params: [("threshold_db".to_owned(), -30.0)].into(),
        ..InsertModel::default()
    };
    apply(
        &mut app,
        Edit::AddInsert {
            target,
            index: 0,
            insert,
        },
    );
    let send = SendModel {
        to: ReturnId(900),
        level_db: -6.0,
        pre_fader: false,
    };
    apply(
        &mut app,
        Edit::AddSend {
            target,
            index: 0,
            send,
        },
    );
    app.project.clone()
}

/// The first [`FRAMES`] of the export.
fn offline(project: &Project) -> Vec<f32> {
    let mut sink = VecSink::default();
    render_project(project, &RenderOptions::default(), &mut sink, None).expect("render");
    sink.samples.truncate(FRAMES * 2);
    sink.samples
}

/// The first [`FRAMES`] of live playback from the start, without the limiter's
/// lookahead, which an export leaves out too.
fn play(app: &mut App, engine: &mut Engine) -> Vec<f32> {
    let latency = engine.latency_frames();
    press(app, "space");
    let mut out = render(engine, FRAMES + latency);
    out.drain(..latency * 2);
    out
}

#[test]
fn a_loaded_song_with_channels_sounds_the_same_live_offline_and_after_a_rebuild() {
    let song = drum_song();
    let path = temp_path("channels");
    let mut writer = App::with_project(song.clone(), None);
    type_command(&mut writer, &format!("w {}", path.display()));
    let loaded = load_song(&path).expect("the saved song loads");
    cleanup(&path);
    assert_eq!(loaded.channels, song.channels);

    let exported = offline(&loaded);
    assert_eq!(exported.len(), FRAMES * 2);
    let mut plain = loaded.clone();
    plain.channels.clear();
    assert_ne!(exported, offline(&plain), "the channel is heard");

    let (mut app, mut engine) = running(loaded);
    assert!(play(&mut app, &mut engine) == exported, "live playback");

    let (mut engine, handle) = Engine::new(EngineConfig {
        sample_rate: 48_000,
    });
    app.attach_audio(handle, "another device".into());
    assert!(play(&mut app, &mut engine) == exported, "a rebuilt device");
}
