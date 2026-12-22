//! Project file I/O: the PLAN.md 7.2 example, the golden file, the header
//! probe, validation on load and atomic save.

use std::path::PathBuf;

use project::ids::{ClipId, MAX_TRACKS, NoteId, PatchId, PatternId, ReturnId, Slot, TrackId};
use project::model::{
    Clip, InsertModel, InstrumentRef, LoopRegion, Note, Output, PanLaw, Pattern, SendModel,
    SidechainModel, Tap, TempoPoint, Track,
};
use project::{
    PROJECT_FORMAT, Project, ProjectError, load_project, project_from_ron, project_to_ron,
    save_project,
};

const PLAN: &str = include_str!("../../../PLAN.md");
const GOLDEN: &str = "tests/fixtures/example.saved.song.ron";

/// The ```ron block of PLAN.md section 7.2, so the doc and the test cannot drift.
fn plan_example() -> &'static str {
    let sec = PLAN.split("### 7.2").nth(1).expect("section 7.2");
    let body = sec.split("```ron\n").nth(1).expect("ron block in 7.2");
    body.split("\n```").next().expect("end of ron block")
}

fn example() -> Project {
    project_from_ron(plan_example()).expect("the PLAN 7.2 example parses")
}

fn invalid(text: &str) -> Vec<String> {
    match project_from_ron(text) {
        Err(ProjectError::Invalid(p)) => p,
        other => panic!("expected Invalid, got {other:?}"),
    }
}

/// A small valid project; tests break one thing at a time.
fn base() -> Project {
    let mut p = Project::default();
    p.patches.push(project::patch::PatchSpec {
        id: PatchId(1),
        name: "Lead".into(),
        ..Default::default()
    });
    p.patterns.push(Pattern {
        id: PatternId(1),
        name: "Hook".into(),
        length: 3840,
        swing: 0.0,
        notes: vec![Note {
            start: 0,
            length: 240,
            pitch: 60,
            velocity: 100,
            ..Note::default()
        }],
    });
    p.mixer.returns.push(project::model::ReturnModel {
        id: ReturnId(1),
        name: "Verb".into(),
        ..Default::default()
    });
    for (id, name) in [(1, "Kick"), (2, "Bass")] {
        p.tracks.push(Track {
            id: TrackId(id),
            name: name.into(),
            instrument: InstrumentRef::Synth(PatchId(1)),
            clips: vec![Clip {
                pattern: PatternId(1),
                start: 0,
                length: 3840,
                ..Clip::default()
            }],
            ..Track::default()
        });
    }
    p
}

/// Saves `p` as text and loads it back through the full validation.
fn reload(p: &Project) -> Result<Project, ProjectError> {
    project_from_ron(&project_to_ron(p))
}

#[test]
fn base_project_is_valid() {
    assert_eq!(reload(&base()).expect("valid"), base());
}

// ---- the PLAN.md 7.2 example ----

#[test]
fn plan_example_values() {
    let p = example();
    assert_eq!(p.meta.title, "First Loop");
    assert_eq!(p.timing.ppq, 960);
    assert_eq!(
        p.timing.tempo,
        vec![TempoPoint {
            tick: 0,
            bpm: 124.0
        }]
    );
    assert_eq!(p.timing.time_signature, (4, 4));
    assert_eq!(
        p.loop_region,
        Some(LoopRegion {
            start: 0,
            end: 15360
        })
    );

    assert_eq!(p.patches.len(), 3);
    assert_eq!(p.patches[0].id, PatchId(1));
    assert_eq!(p.patches[0].lfo.fade_s, 0.3);
    assert_eq!(p.patches[0].oscs[2].semis, -12.0);
    // The hand-written short patch takes defaults for what it omits.
    let bass = &p.patches[1];
    assert_eq!(bass.name, "Sub Pluck Bass");
    assert_eq!(bass.oscs[0].pulse_width, 0.3);
    assert_eq!(bass.oscs[2].level, 0.0);
    assert_eq!(bass.filter.cutoff_hz, 400.0);
    assert_eq!(bass.filter_env.decay_s, 0.15);
    assert_eq!(bass.routing.filter_env_oct, 3.0);
    assert_eq!(bass.routing.lfo_to_pitch_semis, 0.0);
    assert_eq!(bass.pan, 0.0);

    assert_eq!(p.patterns.len(), 3);
    assert_eq!(p.patterns[1].swing, 0.15);
    assert_eq!(p.patterns[2].length, 7680);
    assert_eq!(p.patterns[0].notes.len(), 4);

    assert_eq!(p.tracks.len(), 4);
    let slots: Vec<Slot> = p.tracks.iter().map(|t| t.slot).collect();
    assert_eq!(slots, vec![Slot(0), Slot(1), Slot(2), Slot(3)]);
    assert_eq!(p.tracks[0].instrument, InstrumentRef::Synth(PatchId(3)));
    assert_eq!(p.tracks[0].strip.fader_db, -2.0);
    assert_eq!(p.tracks[2].clips.len(), 2);

    let comp = &p.tracks[1].strip.inserts[0];
    assert_eq!(comp.kind, project::model::EffectKind::Compressor);
    assert_eq!(
        comp.sidechain,
        Some(SidechainModel {
            track: TrackId(1),
            tap: Tap::PreFader
        })
    );
    assert_eq!(comp.params["ratio"], 4.0);

    let lead = &p.tracks[2].strip;
    let eq: &InsertModel = &lead.inserts[0];
    assert_eq!(eq.params.len(), 3);
    assert_eq!(eq.params["b3_gain_db"], 2.0);
    assert_eq!(eq.sidechain, None);
    assert_eq!(lead.output, Output::Master);
    assert_eq!(
        lead.sends,
        vec![SendModel {
            to: ReturnId(1),
            level_db: -10.0,
            pre_fader: false
        }]
    );
    assert_eq!(lead.pan, 0.15);

    assert_eq!(p.mixer.pan_law, PanLaw::Minus3dB);
    assert_eq!(p.mixer.returns[0].name, "Reverb");
    assert_eq!(p.mixer.master.inserts.len(), 2);
    assert_eq!(p.mixer.master.limiter.ceiling_db, -1.0);
    assert_eq!(p.mixer.master.limiter.release_ms, 80.0);
}

#[test]
fn plan_example_session_state() {
    let p = example();
    let mut ids: Vec<u64> = p
        .patterns
        .iter()
        .flat_map(|x| x.notes.iter().map(|n| n.id.0))
        .chain(p.tracks.iter().flat_map(|t| t.clips.iter().map(|c| c.id.0)))
        .collect();
    let n = ids.len();
    assert_eq!(n, 12 + 5, "12 notes + 5 clips");
    ids.sort_unstable();
    assert_eq!(ids, (1..=n as u64).collect::<Vec<_>>(), "sequential from 1");
    assert_eq!(p.next_session_id, n as u64 + 1);
    assert_eq!(p.next_id, 5, "ids 1..=4 are in use");
}

#[test]
fn example_round_trips_exactly() {
    let p = example();
    let text = project_to_ron(&p);
    assert_eq!(project_from_ron(&text).expect("reload"), p);
    assert_eq!(project_to_ron(&project_from_ron(&text).unwrap()), text);
}

#[test]
fn golden_file() {
    let text = project_to_ron(&example());
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(GOLDEN);
    if std::env::var_os("SYNTH_UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, &text).expect("write golden");
    }
    let want = std::fs::read_to_string(&path).expect("golden file");
    assert_eq!(
        text, want,
        "saved output changed; rerun with SYNTH_UPDATE_GOLDEN=1 if intended"
    );
}

#[test]
fn saved_layout_claims() {
    // PLAN 7.2: each note, clip and oscillator is one line, and None fields are not written.
    let text = project_to_ron(&example());
    for needle in [
        "(start:0,length:240,pitch:36,velocity:110)",
        "(pattern:1,start:0,length:15360,offset:0,muted:false)",
        "(wave:Saw,level:0.8,semis:0.0,cents:-7.0,pulse_width:0.5)",
    ] {
        let squashed: String = text.split_whitespace().collect();
        assert!(squashed.contains(needle), "{needle}");
    }
    let line_with = |s: &str| text.lines().filter(|l| l.contains(s)).count();
    assert!(line_with("pitch: 36") >= 4);
    assert_eq!(
        line_with("sidechain:"),
        2,
        "the bass and the master compressor have one"
    );
    assert!(text.ends_with(")\n"));
}

// ---- header probe ----

#[test]
fn newer_version_with_unknown_shape_is_too_new() {
    let text = r#"(format: "synth-project", version: 2, project: [1, (a: "x"), Foo(3)])"#;
    assert!(matches!(
        project_from_ron(text),
        Err(ProjectError::TooNew(2))
    ));
}

#[test]
fn preset_file_is_wrong_format() {
    let text = r#"(format: "synth-patch", version: 1, patch: (name: "x"))"#;
    match project_from_ron(text) {
        Err(ProjectError::WrongFormat(f)) => assert_eq!(f, "synth-patch"),
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        project_from_ron("(project: ())"),
        Err(ProjectError::WrongFormat(f)) if f.is_empty()
    ));
}

#[test]
fn version_zero_counts_as_one() {
    let text = format!(r#"(format: "{PROJECT_FORMAT}", version: 0, project: ())"#);
    // An empty project is valid RON but has no tempo problem: defaults apply.
    assert!(project_from_ron(&text).is_ok());
    let text = format!(r#"(format: "{PROJECT_FORMAT}", project: (meta: (title: "t")))"#);
    assert_eq!(project_from_ron(&text).unwrap().meta.title, "t");
}

#[test]
fn unknown_fields_are_ignored() {
    let text = format!(
        r#"(format: "{PROJECT_FORMAT}", version: 1, extra: 5, project: (future: [1], meta: (title: "t", x: 1)))"#
    );
    assert_eq!(project_from_ron(&text).unwrap().meta.title, "t");
}

#[test]
fn parse_errors_carry_a_position() {
    let err = project_from_ron("(format: \"synth-project\",\n version: )").unwrap_err();
    match err {
        ProjectError::Parse(msg) => assert!(msg.contains("2:"), "{msg}"),
        other => panic!("{other:?}"),
    }
    let text = format!(r#"(format: "{PROJECT_FORMAT}", version: 1, project: (tracks: 5))"#);
    assert!(matches!(
        project_from_ron(&text),
        Err(ProjectError::Parse(_))
    ));
}

#[test]
fn hostile_input_never_panics() {
    let mut inputs: Vec<String> = vec![
        String::new(),
        "(".into(),
        ")".into(),
        "\u{0}\u{1}\u{ff}".into(),
        "garbage".into(),
        "[[[[".into(),
        "(format: \"synth-project\", version: 99999999999999)".into(),
        "(format: \"synth-project\", version: -1)".into(),
    ];
    for depth in [100, 1000, 100_000] {
        inputs.push("(".repeat(depth));
        inputs.push("[".repeat(depth));
        inputs.push(format!(
            "(format: \"{PROJECT_FORMAT}\", project: {}{})",
            "[".repeat(depth),
            "]".repeat(depth)
        ));
        inputs.push(format!(
            "(format: \"{PROJECT_FORMAT}\", other: {})",
            "(a:".repeat(depth)
        ));
    }
    for i in &inputs {
        let _ = project_from_ron(i);
    }
}

// ---- clamping ----

#[test]
fn values_are_clamped() {
    let mut p = base();
    p.timing.tempo[0].bpm = f32::NAN;
    p.timing.tempo.push(TempoPoint {
        tick: 960,
        bpm: 5000.0,
    });
    p.patterns[0].swing = 7.0;
    p.patterns[0].length = -4;
    p.patterns[0].notes = vec![
        Note {
            start: 50,
            length: 0,
            pitch: 200,
            velocity: 0,
            ..Note::default()
        },
        Note {
            start: 10,
            length: 5,
            pitch: 9,
            velocity: 255,
            ..Note::default()
        },
        Note {
            start: 10,
            length: 5,
            pitch: 3,
            velocity: 9,
            ..Note::default()
        },
    ];
    p.tracks[0].clips[0].offset = -5;
    p.tracks[0].clips[0].length = 0;
    p.tracks[0].strip.pan = f32::NAN;
    p.tracks[0].strip.fader_db = 1.0e9;
    p.mixer.master.limiter.ceiling_db = 6.0;
    let q = reload(&p).expect("clamped, not rejected");
    assert_eq!(q.timing.tempo[0].bpm, 120.0);
    assert_eq!(q.timing.tempo[1].bpm, 999.0);
    assert_eq!(q.patterns[0].swing, 1.0);
    assert_eq!(q.patterns[0].length, 1);
    let notes: Vec<_> = q.patterns[0]
        .notes
        .iter()
        .map(|n| (n.start, n.length, n.pitch, n.velocity))
        .collect();
    assert_eq!(
        notes,
        vec![(10, 5, 3, 9), (10, 5, 9, 127), (50, 1, 127, 1)],
        "sorted and clamped"
    );
    assert_eq!(q.tracks[0].clips[0].offset, 0);
    assert_eq!(q.tracks[0].clips[0].length, 1);
    assert_eq!(q.tracks[0].strip.pan, 0.0);
    assert_eq!(q.tracks[0].strip.fader_db, 6.0);
    assert_eq!(q.mixer.master.limiter.ceiling_db, 0.0);
}

#[test]
fn session_ids_and_slots_are_assigned() {
    let mut p = base();
    p.tracks[1].slot = Slot(40);
    p.tracks[0].clips[0].id = ClipId(99);
    let q = reload(&p).unwrap();
    assert_eq!(q.tracks[0].slot, Slot(0));
    assert_eq!(q.tracks[1].slot, Slot(1));
    assert_eq!(q.patterns[0].notes[0].id, NoteId(1));
    assert_eq!(q.tracks[0].clips[0].id, ClipId(2));
    assert_eq!(q.tracks[1].clips[0].id, ClipId(3));
    assert_eq!(q.next_session_id, 4);
    // Equality ignores slots and session ids.
    assert_eq!(p, q);
}

#[test]
fn next_id_is_recomputed_not_trusted() {
    let mut p = base();
    p.next_id = 1;
    p.mixer.returns[0].id = ReturnId(41);
    assert_eq!(reload(&p).unwrap().next_id, 42);
    assert_eq!(reload(&Project::default()).unwrap().next_id, 1);
}

// ---- reported problems ----

fn has(problems: &[String], needle: &str) -> bool {
    problems.iter().any(|m| m.contains(needle))
}

#[test]
fn duplicate_ids_are_reported() {
    let mut p = base();
    p.tracks[1].id = TrackId(1);
    p.patterns.push(Pattern {
        id: PatternId(1),
        name: "Again".into(),
        ..Pattern::default()
    });
    p.patches.push(project::patch::PatchSpec {
        id: PatchId(1),
        name: "Twin".into(),
        ..Default::default()
    });
    p.mixer.returns.push(project::model::ReturnModel {
        id: ReturnId(1),
        name: "Echo".into(),
        ..Default::default()
    });
    let m = invalid(&project_to_ron(&p));
    assert!(has(&m, "duplicate track id 1 (\"Bass\")"), "{m:?}");
    assert!(has(&m, "duplicate pattern id 1 (\"Again\")"), "{m:?}");
    assert!(has(&m, "duplicate patch id 1 (\"Twin\")"), "{m:?}");
    assert!(has(&m, "duplicate return id 1 (\"Echo\")"), "{m:?}");
}

#[test]
fn dangling_references_are_reported() {
    let mut p = base();
    p.tracks[0].clips[0].pattern = PatternId(9);
    p.tracks[1].instrument = InstrumentRef::Synth(PatchId(8));
    p.tracks[0].strip.sends.push(SendModel {
        to: ReturnId(7),
        level_db: 0.0,
        pre_fader: false,
    });
    p.tracks[1].strip.inserts.push(InsertModel {
        sidechain: Some(SidechainModel {
            track: TrackId(6),
            tap: Tap::PostFader,
        }),
        ..InsertModel::default()
    });
    p.mixer.master.inserts.push(InsertModel {
        sidechain: Some(SidechainModel {
            track: TrackId(5),
            tap: Tap::PostFader,
        }),
        ..InsertModel::default()
    });
    let m = invalid(&project_to_ron(&p));
    assert!(
        has(&m, "track \"Kick\": clip at tick 0 names missing pattern 9"),
        "{m:?}"
    );
    assert!(
        has(&m, "track \"Bass\": instrument names missing patch 8"),
        "{m:?}"
    );
    assert!(has(&m, "track \"Kick\": send to missing return 7"), "{m:?}");
    assert!(
        has(&m, "track \"Bass\": sidechain names missing track 6"),
        "{m:?}"
    );
    assert!(has(&m, "master: sidechain names missing track 5"), "{m:?}");
}

#[test]
fn overlapping_clips_are_reported_but_touching_is_fine() {
    let mut p = base();
    p.tracks[1].clips.push(Clip {
        pattern: PatternId(1),
        start: 3840,
        length: 100,
        ..Clip::default()
    });
    assert!(reload(&p).is_ok(), "touching clips");
    p.tracks[1].clips.push(Clip {
        pattern: PatternId(1),
        start: 3900,
        length: 100,
        ..Clip::default()
    });
    let m = invalid(&project_to_ron(&p));
    assert!(
        has(&m, "track \"Bass\": clips at tick 3840 and 3900 overlap"),
        "{m:?}"
    );
}

#[test]
fn too_many_tracks_is_reported() {
    let mut p = base();
    for i in 0..=MAX_TRACKS as u32 {
        p.tracks.push(Track {
            id: TrackId(100 + i),
            name: format!("T{i}"),
            instrument: InstrumentRef::Synth(PatchId(1)),
            ..Track::default()
        });
    }
    let m = invalid(&project_to_ron(&p));
    assert!(has(&m, "at most 64"), "{m:?}");
}

#[test]
fn bad_timing_is_reported() {
    type Case = (Box<dyn Fn(&mut Project)>, &'static str);
    let cases: Vec<Case> = vec![
        (Box::new(|p| p.timing.tempo.clear()), "tempo list is empty"),
        (Box::new(|p| p.timing.tempo[0].tick = 5), "start at tick 0"),
        (
            Box::new(|p| {
                p.timing.tempo.push(TempoPoint {
                    tick: 960,
                    bpm: 90.0,
                });
                p.timing.tempo.push(TempoPoint {
                    tick: 960,
                    bpm: 91.0,
                });
            }),
            "strictly increasing",
        ),
        (
            Box::new(|p| {
                p.loop_region = Some(LoopRegion {
                    start: 100,
                    end: 100,
                })
            }),
            "loop region",
        ),
        (Box::new(|p| p.timing.ppq = 480), "ppq is 480"),
        (
            Box::new(|p| p.timing.time_signature = (0, 4)),
            "time signature 0/4",
        ),
        (
            Box::new(|p| p.timing.time_signature = (4, 6)),
            "time signature 4/6",
        ),
        (
            Box::new(|p| p.timing.time_signature = (33, 4)),
            "time signature 33/4",
        ),
        (
            Box::new(|p| p.timing.time_signature = (4, 64)),
            "time signature 4/64",
        ),
    ];
    for (mutate, needle) in cases {
        let mut p = base();
        mutate(&mut p);
        let m = invalid(&project_to_ron(&p));
        assert!(has(&m, needle), "{needle}: {m:?}");
    }
    for ok in [(1, 1), (7, 8), (32, 32), (3, 16)] {
        let mut p = base();
        p.timing.time_signature = ok;
        assert!(reload(&p).is_ok(), "{ok:?}");
    }
}

// ---- save and load ----

fn temp_dir(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("synth-project-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn save_and_load_round_trip_atomically() {
    let dir = temp_dir("save");
    let path = dir.join("a.song.ron");
    let p = example();
    save_project(&path, &p).unwrap();
    assert_eq!(load_project(&path).unwrap(), p);
    // Saving again over an existing file replaces it and leaves no .tmp behind.
    let mut q = p.clone();
    q.meta.title = "Second".into();
    save_project(&path, &q).unwrap();
    assert_eq!(load_project(&path).unwrap().meta.title, "Second");
    let names: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, vec![std::ffi::OsString::from("a.song.ron")]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn failed_save_leaves_no_tmp_and_load_reports_io() {
    let dir = temp_dir("fail");
    // The target is a directory, so the rename fails.
    let path = dir.join("target.song.ron");
    std::fs::create_dir(&path).unwrap();
    assert!(save_project(&path, &base()).is_err());
    assert!(!dir.join("target.song.ron.tmp").exists());
    assert!(matches!(
        load_project(&dir.join("missing")),
        Err(ProjectError::Io(_))
    ));
    assert!(
        load_project(&dir.join("missing"))
            .unwrap_err()
            .to_string()
            .contains("cannot read")
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn errors_display() {
    for e in [
        ProjectError::Parse("x".into()),
        ProjectError::WrongFormat(String::new()),
        ProjectError::WrongFormat("f".into()),
        ProjectError::TooNew(3),
        ProjectError::Invalid(vec!["a".into(), "b".into()]),
    ] {
        assert!(!e.to_string().is_empty());
    }
    let e: &dyn std::error::Error = &ProjectError::Invalid(vec![]);
    assert!(e.source().is_none());
}

// ---- review follow-ups ----

#[test]
fn a_byte_order_mark_is_ignored() {
    let text = format!("\u{feff}{}", plan_example());
    assert_eq!(project_from_ron(&text).unwrap(), example());
}

#[test]
fn loop_region_ticks_are_clamped_on_load() {
    let mut p = base();
    p.loop_region = Some(LoopRegion {
        start: -9_000_000_000_000_000_000,
        end: 9_000_000_000_000_000_000,
    });
    let q = reload(&p).unwrap();
    assert_eq!(
        q.loop_region,
        Some(LoopRegion {
            start: 0,
            end: 1_099_511_627_776
        })
    );
}

#[test]
fn tempo_ticks_beyond_the_limit_are_clamped_then_reported_if_they_collide() {
    let mut p = base();
    p.timing.tempo.push(TempoPoint {
        tick: 9_000_000_000_000_000_000,
        bpm: 50.0,
    });
    let q = reload(&p).unwrap();
    assert_eq!(q.timing.tempo[1].tick, 1_099_511_627_776);
    p.timing.tempo.push(TempoPoint {
        tick: 9_100_000_000_000_000_000,
        bpm: 50.0,
    });
    let m = invalid(&project_to_ron(&p));
    assert!(has(&m, "strictly increasing"), "{m:?}");
}

#[test]
fn numbers_are_clamped_on_both_sides() {
    const MAX: i64 = 1_099_511_627_776;
    let mut p = base();
    p.timing.tempo[0].bpm = 1.0;
    p.patterns[0].length = i64::MAX;
    p.patterns[0].notes[0].start = i64::MAX;
    p.patterns[0].notes[0].length = i64::MAX;
    p.tracks[0].clips[0] = Clip {
        pattern: PatternId(1),
        start: i64::MAX,
        length: i64::MAX,
        offset: i64::MAX,
        ..Clip::default()
    };
    p.tracks[1].clips.clear();
    p.tracks[0].strip.trim_db = 99.0;
    p.tracks[0].strip.fader_db = -999.0;
    p.tracks[0].strip.sends = vec![
        SendModel {
            to: ReturnId(1),
            level_db: f32::NAN,
            pre_fader: false,
        },
        SendModel {
            to: ReturnId(2),
            level_db: 99.0,
            pre_fader: false,
        },
    ];
    p.mixer.returns.push(project::model::ReturnModel {
        id: ReturnId(2),
        name: "Echo".into(),
        ..Default::default()
    });
    p.mixer.master.fader_db = 99.0;
    p.mixer.master.limiter.release_ms = 0.0;
    p.mixer.master.inserts = vec![InsertModel {
        params: [("a".to_string(), f32::INFINITY), ("b".to_string(), 1.0)].into(),
        ..InsertModel::default()
    }];
    let q = reload(&p).unwrap();
    assert_eq!(q.timing.tempo[0].bpm, 20.0);
    assert_eq!(q.patterns[0].length, MAX);
    assert_eq!(q.patterns[0].notes[0].start, MAX);
    assert_eq!(q.patterns[0].notes[0].length, MAX);
    let c = &q.tracks[0].clips[0];
    assert_eq!((c.start, c.length, c.offset), (MAX, MAX, MAX));
    assert_eq!(q.tracks[0].strip.trim_db, 24.0);
    assert_eq!(q.tracks[0].strip.fader_db, -120.0);
    assert_eq!(q.tracks[0].strip.sends[0].level_db, -120.0);
    assert_eq!(q.tracks[0].strip.sends[1].level_db, 6.0);
    assert_eq!(q.mixer.master.fader_db, 6.0);
    assert_eq!(q.mixer.master.limiter.release_ms, 1.0);
    let params = &q.mixer.master.inserts[0].params;
    assert!(!params.contains_key("a") && params.contains_key("b"));

    let mut p = base();
    p.mixer.master.limiter.release_ms = 1.0e9;
    p.tracks[0].strip.trim_db = -99.0;
    p.patterns[0].notes[0].start = -1;
    p.tracks[0].clips[0].start = -1;
    let q = reload(&p).unwrap();
    assert_eq!(q.mixer.master.limiter.release_ms, 2000.0);
    assert_eq!(q.tracks[0].strip.trim_db, -60.0);
    assert_eq!(q.patterns[0].notes[0].start, 0);
    assert_eq!(q.tracks[0].clips[0].start, 0);
}

#[test]
fn exactly_max_tracks_is_accepted() {
    let mut p = base();
    let have = p.tracks.len();
    for i in 0..(MAX_TRACKS - have) as u32 {
        p.tracks.push(Track {
            id: TrackId(100 + i),
            name: format!("T{i}"),
            instrument: InstrumentRef::Synth(PatchId(1)),
            ..Track::default()
        });
    }
    assert_eq!(p.tracks.len(), MAX_TRACKS);
    assert_eq!(reload(&p).unwrap().tracks.len(), MAX_TRACKS);
    p.tracks.push(Track {
        id: TrackId(999),
        name: "one too many".into(),
        instrument: InstrumentRef::Synth(PatchId(1)),
        ..Track::default()
    });
    assert!(has(&invalid(&project_to_ron(&p)), "at most 64"));
}

#[test]
fn return_strips_are_checked_for_references() {
    let mut p = base();
    p.mixer.returns[0].strip.sends = vec![SendModel {
        to: ReturnId(77),
        ..SendModel::default()
    }];
    let m = invalid(&project_to_ron(&p));
    assert!(has(&m, "send to missing return 77"), "{m:?}");
    let mut p = base();
    p.mixer.returns[0].strip.inserts = vec![InsertModel {
        sidechain: Some(SidechainModel {
            track: TrackId(88),
            ..SidechainModel::default()
        }),
        ..InsertModel::default()
    }];
    let m = invalid(&project_to_ron(&p));
    assert!(has(&m, "missing track 88"), "{m:?}");
}

#[test]
fn error_text_and_source() {
    let e = project_from_ron("()").unwrap_err();
    assert!(e.to_string().contains("no format field"), "{e}");
    let dir = temp_dir("source");
    let e = load_project(&dir.join("missing")).unwrap_err();
    assert!(std::error::Error::source(&e).is_some());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_stale_tmp_file_is_replaced_or_removed() {
    let dir = temp_dir("stale");
    let path = dir.join("a.song.ron");
    let tmp = dir.join("a.song.ron.tmp");
    std::fs::write(&tmp, "junk").unwrap();
    save_project(&path, &base()).unwrap();
    assert!(!tmp.exists());
    assert_eq!(load_project(&path).unwrap(), base());
    // A failed save also removes it.
    let bad = dir.join("target.song.ron");
    std::fs::create_dir(&bad).unwrap();
    let bad_tmp = dir.join("target.song.ron.tmp");
    std::fs::write(&bad_tmp, "junk").unwrap();
    assert!(save_project(&bad, &base()).is_err());
    assert!(!bad_tmp.exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

// ---- M8 stage 1b: solo_safe, return slots, routing ----

fn compressor_keyed_by(track: u32) -> InsertModel {
    InsertModel {
        kind: project::model::EffectKind::Compressor,
        sidechain: Some(SidechainModel {
            track: TrackId(track),
            tap: Tap::PostFader,
        }),
        ..InsertModel::default()
    }
}

#[test]
fn hand_written_return_without_solo_safe_is_safe() {
    let p = base();
    let text = project_to_ron(&p);
    assert!(!text.contains("solo_safe"), "unset is not written");
    let q = project_from_ron(&text).unwrap();
    let r = &q.mixer.returns[0].strip;
    assert_eq!(r.solo_safe, None);
    assert!(r.effective_solo_safe(true));
    assert!(!q.tracks[0].strip.effective_solo_safe(false));
}

#[test]
fn solo_safe_some_false_round_trips() {
    let mut p = base();
    p.mixer.returns[0].strip.solo_safe = Some(false);
    p.tracks[0].strip.solo_safe = Some(true);
    let text = project_to_ron(&p);
    assert!(text.contains("solo_safe"));
    let q = project_from_ron(&text).unwrap();
    assert_eq!(q, p);
    assert_eq!(
        (
            q.mixer.returns[0].strip.effective_solo_safe(true),
            q.tracks[0].strip.effective_solo_safe(false),
        ),
        (false, true)
    );
}

#[test]
fn return_slots_assigned_on_load() {
    let mut p = base();
    for id in [5, 3] {
        p.mixer.returns.push(project::model::ReturnModel {
            id: ReturnId(id),
            name: format!("R{id}"),
            slot: Slot(77),
            ..Default::default()
        });
    }
    let q = reload(&p).unwrap();
    let slots: Vec<u8> = q.mixer.returns.iter().map(|r| r.slot.0).collect();
    assert_eq!(slots, [0, 1, 2]);
    assert_eq!(q.free_return_slot(), Some(Slot(3)));
    assert_eq!(p, q, "equality ignores slots");
}

#[test]
fn return_with_sends_is_invalid() {
    let mut p = base();
    p.mixer.returns[0].strip.sends = vec![SendModel {
        to: ReturnId(1),
        ..SendModel::default()
    }];
    let m = invalid(&project_to_ron(&p));
    assert!(has(&m, "returns cannot have sends"), "{m:?}");
}

#[test]
fn return_output_is_clamped_to_master() {
    let mut p = base();
    p.mixer.returns[0].strip.output = Output::None;
    let q = reload(&p).unwrap();
    assert_eq!(q.mixer.returns[0].strip.output, Output::Master);
}

#[test]
fn cycle_in_file_is_invalid() {
    let mut p = base();
    p.tracks[0].strip.inserts = vec![compressor_keyed_by(2)];
    p.tracks[1].strip.inserts = vec![compressor_keyed_by(1)];
    let m = invalid(&project_to_ron(&p));
    assert!(has(&m, "sidechain cycle"), "{m:?}");
}

#[test]
fn sidechain_on_an_effect_without_a_key_input_is_invalid() {
    let mut p = base();
    let mut eq = compressor_keyed_by(2);
    eq.kind = project::model::EffectKind::Eq;
    p.tracks[0].strip.inserts = vec![eq];
    let m = invalid(&project_to_ron(&p));
    assert!(has(&m, "no sidechain input"), "{m:?}");
}

#[test]
fn a_valid_sidechain_loads() {
    let mut p = base();
    p.tracks[0].strip.inserts = vec![compressor_keyed_by(2)];
    assert_eq!(reload(&p).unwrap(), p);
}

#[test]
fn too_many_returns_inserts_and_duplicate_sends_are_reported() {
    let mut p = base();
    for id in 2..=9 {
        p.mixer.returns.push(project::model::ReturnModel {
            id: ReturnId(id),
            name: format!("R{id}"),
            ..Default::default()
        });
    }
    p.tracks[0].strip.inserts = vec![InsertModel::default(); 9];
    let send = SendModel {
        to: ReturnId(1),
        ..SendModel::default()
    };
    p.tracks[1].strip.sends = vec![send, send];
    let m = invalid(&project_to_ron(&p));
    assert!(has(&m, "9 returns, but at most 8"), "{m:?}");
    assert!(has(&m, "9 inserts, but at most 8"), "{m:?}");
    assert!(has(&m, "two sends to return 1"), "{m:?}");
}
