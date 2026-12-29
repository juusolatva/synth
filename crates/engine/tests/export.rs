//! WAV export to a file: what an existing file goes through when a render
//! fails or cannot work, and how the tail ends.

mod common;

use std::io;
use std::path::{Path, PathBuf};

use common::{BAR, SR, clip, note, pattern, project, track};
use engine::offline::{
    BitDepth, ExportWatch, RenderError, RenderOptions, RenderRange, RenderStats, VecSink,
    check_wav_export, render_project, render_project_to_wav, write_wav,
};
use project::automation::{AutoLane, AutoPoint};
use project::model::{EffectKind, InsertModel, Project};

/// Frames of the fade at the end of a tail that is cut.
const FADE: usize = SR as usize / 20;

fn opts() -> RenderOptions {
    RenderOptions {
        sample_rate: SR,
        ..RenderOptions::default()
    }
}

/// An eighth note at the start of one bar (2 s).
fn blip() -> Project {
    project(
        &[(0, 120.0)],
        vec![pattern(1, BAR, 0.0, vec![note(0, BAR / 8, 69, 100)])],
        vec![track(1, 0, vec![clip(1, 0, BAR, 0)])],
        None,
    )
}

/// [`blip`] through a delay.
fn echoed(time_ms: f32, feedback: f32) -> Project {
    let mut p = blip();
    p.tracks[0].strip.inserts.push(InsertModel {
        kind: EffectKind::Delay,
        params: [
            ("time_ms".to_owned(), time_ms),
            ("feedback".to_owned(), feedback),
            ("mix".to_owned(), 0.5),
        ]
        .into(),
        ..InsertModel::default()
    });
    p
}

fn render_vec(p: &Project, o: &RenderOptions) -> (Vec<f32>, RenderStats) {
    let mut sink = VecSink::default();
    let stats = render_project(p, o, &mut sink, None).expect("render");
    (sink.samples, stats)
}

/// A directory of this test's own, removed with it.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("synth-export-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        Self(dir)
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    /// The names in it, sorted: a temporary file left behind shows.
    fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.0)
            .expect("the dir")
            .map(|e| e.expect("an entry").file_name().display().to_string())
            .collect();
        names.sort();
        names
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Exports [`blip`] to `target`, failing the check of number `fail_at`
/// (from 1). Returns the result and how often it was asked.
fn export_failing(target: &Path, fail_at: usize) -> (Result<RenderStats, RenderError>, usize) {
    let mut asked = 0;
    let watch = ExportWatch {
        progress: None,
        replace: true,
        check: &mut || {
            asked += 1;
            if asked == fail_at {
                Err(io::ErrorKind::Interrupted.into())
            } else {
                Ok(())
            }
        },
    };
    let result = write_wav(&blip(), &opts(), target, watch);
    (result, asked)
}

#[test]
fn a_failure_at_any_step_leaves_the_old_file_and_nothing_else() {
    let dir = Dir::new("failure");
    let out = dir.file("old.wav");
    let (ok, steps) = export_failing(&dir.file("new.wav"), 0);
    ok.expect("an export that is left alone");
    assert!(steps > 10, "{steps} steps");
    std::fs::remove_file(dir.file("new.wav")).unwrap();
    std::fs::write(&out, b"the old file").unwrap();
    // The first and a middle write, then before the file is finalized and
    // before it replaces the old one.
    for fail_at in [1, steps / 2, steps - 1, steps] {
        let (result, asked) = export_failing(&out, fail_at);
        assert!(
            matches!(&result, Err(RenderError::Io(e)) if e.kind() == io::ErrorKind::Interrupted),
            "step {fail_at}: {result:?}"
        );
        assert_eq!(asked, fail_at, "nothing more is asked after a failure");
        assert_eq!(std::fs::read(&out).unwrap(), b"the old file");
        assert_eq!(dir.names(), ["old.wav"], "step {fail_at}");
    }
}

/// The permission bits of the temporary file in `dir`.
fn temp_mode(dir: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    let temp = std::fs::read_dir(dir)
        .expect("the dir")
        .map(|e| e.expect("an entry"))
        .find(|e| e.file_name().display().to_string().ends_with(".tmp"))
        .expect("a temporary file");
    temp.metadata().expect("its metadata").permissions().mode() & 0o777
}

#[test]
fn the_last_check_comes_when_the_file_is_ready_to_be_renamed() {
    use std::os::unix::fs::PermissionsExt;
    let dir = Dir::new("last-check");
    let out = dir.file("old.wav");
    std::fs::write(&out, b"the old file").unwrap();
    std::fs::set_permissions(&out, std::fs::Permissions::from_mode(0o640)).unwrap();
    let mut modes = Vec::new();
    let watch = ExportWatch {
        progress: None,
        replace: true,
        check: &mut || {
            modes.push(temp_mode(&dir.0));
            Ok(())
        },
    };
    write_wav(&blip(), &opts(), &out, watch).expect("export");
    // The old file's permissions are copied just before the fsync, so the
    // check after it sees them. Until then only the owner can read the audio.
    let (last, before) = modes.split_last().expect("checks");
    assert_eq!(*last, 0o640);
    assert!(before.iter().all(|mode| *mode == 0o600), "{before:?}");
}

/// Even one that appears after the last look at the target.
#[test]
fn without_replace_a_file_that_appears_during_the_export_is_kept() {
    let dir = Dir::new("appears");
    let (_, steps) = export_failing(&dir.file("steps.wav"), 0);
    std::fs::remove_file(dir.file("steps.wav")).unwrap();
    let out = dir.file("new.wav");
    let mut asked = 0;
    let watch = ExportWatch {
        progress: None,
        replace: false,
        check: &mut || {
            asked += 1;
            if asked == steps {
                std::fs::write(&out, b"someone's")?;
            }
            Ok(())
        },
    };
    let result = write_wav(&blip(), &opts(), &out, watch);
    assert!(
        matches!(&result, Err(RenderError::Io(e)) if e.kind() == io::ErrorKind::AlreadyExists),
        "{result:?}"
    );
    assert_eq!(std::fs::read(&out).unwrap(), b"someone's");
    assert_eq!(dir.names(), ["new.wav"]);
}

#[test]
fn options_that_cannot_work_create_nothing() {
    let dir = Dir::new("options");
    let out = dir.file("old.wav");
    std::fs::write(&out, b"the old file").unwrap();
    let no_loop = RenderOptions {
        range: RenderRange::Loop,
        ..opts()
    };
    let err = render_project_to_wav(&blip(), &no_loop, &out, None).unwrap_err();
    assert!(matches!(err, RenderError::NoLoop), "{err}");
    // Four hours at 24 bits is more than 4 GiB.
    let mut long = blip();
    long.tracks[0].clips[0].start = 7500 * BAR;
    let wide = RenderOptions {
        depth: BitDepth::I24,
        ..opts()
    };
    let err = render_project_to_wav(&long, &wide, &out, None).unwrap_err();
    assert!(matches!(err, RenderError::TooLong), "{err}");
    let narrow = RenderOptions {
        depth: BitDepth::I16,
        ..opts()
    };
    check_wav_export(&long, &narrow).expect("16 bits fit");
    assert_eq!(std::fs::read(&out).unwrap(), b"the old file");
    assert_eq!(dir.names(), ["old.wav"]);
}

#[test]
fn an_export_follows_a_symlink_and_keeps_the_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let dir = Dir::new("links");
    let real = dir.file("real.wav");
    std::fs::write(&real, b"old").unwrap();
    std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o640)).unwrap();
    let link = dir.file("link.wav");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    render_project_to_wav(&blip(), &opts(), &link, None).expect("export");
    assert!(
        std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    let written = std::fs::metadata(&real).unwrap();
    assert!(written.len() > 1000);
    assert_eq!(written.permissions().mode() & 0o777, 0o640);

    let dangling = dir.file("dangling.wav");
    std::os::unix::fs::symlink(dir.file("gone.wav"), &dangling).unwrap();
    render_project_to_wav(&blip(), &opts(), &dangling, None).unwrap_err();
    std::fs::create_dir(dir.file("folder.wav")).unwrap();
    let err = render_project_to_wav(&blip(), &opts(), &dir.file("folder.wav"), None).unwrap_err();
    assert!(matches!(err, RenderError::BadOptions(_)), "{err}");
    assert_eq!(
        dir.names(),
        ["dangling.wav", "folder.wav", "link.wav", "real.wav"]
    );
}

/// The peak of 200 ms from `from_s` seconds on.
fn peak_at(samples: &[f32], from_s: f64) -> f32 {
    let at = |s: f64| (s * f64::from(SR)) as usize * 2;
    samples
        .get(at(from_s)..at(from_s + 0.2))
        .map_or(0.0, |w| w.iter().fold(0.0, |m, x| m.max(x.abs())))
}

#[test]
fn a_tail_waits_for_the_echoes_of_a_slow_delay() {
    // Echoes 1.5 s apart, after a range of 2 s.
    let (samples, stats) = render_vec(&echoed(1500.0, 0.2), &opts());
    assert!(peak_at(&samples, 2.2) < 1e-4, "a gap longer than 0.5 s");
    for echo_s in [3.0, 4.5] {
        assert!(peak_at(&samples, echo_s) > 1e-3, "the echo at {echo_s} s");
    }
    assert!(!stats.tail_capped);
    let quiet = (f64::from(SR) * 1.5 * 1.1) as usize;
    assert!(
        samples[samples.len() - quiet * 2..]
            .iter()
            .all(|x| x.abs() < 1e-4),
        "it ends after a quiet longer than the delay"
    );
}

#[test]
fn a_tail_cut_at_its_maximum_is_faded_out() {
    // Echoes that are still loud long after the longer of the two maxima.
    let song = echoed(300.0, 0.98);
    let max = |max_tail_s| RenderOptions {
        max_tail_s,
        ..opts()
    };
    let (cut, stats) = render_vec(&song, &max(1.0));
    let (longer, _) = render_vec(&song, &max(2.0));
    assert!(stats.tail_capped);
    assert_eq!(stats.tail_frames, u64::from(SR));
    let frames = cut.len() / 2;
    let faded = frames - FADE;
    assert!(cut[..faded * 2] == longer[..faded * 2]);
    for i in 0..FADE {
        let gain = ((FADE - 1 - i) as f64 / FADE as f64) as f32;
        let at = (faded + i) * 2;
        assert_eq!(cut[at], longer[at] * gain, "left, frame {i} of the fade");
        assert_eq!(cut[at + 1], longer[at + 1] * gain, "right, frame {i}");
    }
    assert!(longer[faded * 2..frames * 2].iter().any(|x| x.abs() > 1e-3));
    assert_eq!(cut[cut.len() - 2..], [0.0, 0.0]);
}

/// A square tremolo at full depth, silent from 2 s to 4 s.
const SLOW: &[(&str, f32)] = &[("rate_hz", 0.25), ("depth", 1.0), ("shape", 2.0)];

/// [`blip`] through `first` (a delay or reverb) and a tremolo at `params`.
fn trembling(first: InsertModel, params: &[(&str, f32)]) -> Project {
    let mut p = blip();
    let tremolo = InsertModel {
        kind: EffectKind::Tremolo,
        params: params.iter().map(|&(k, v)| (k.to_owned(), v)).collect(),
        ..InsertModel::default()
    };
    p.tracks[0].strip.inserts = vec![first, tremolo];
    p
}

/// The tail of `p` is still there after the tremolo's first quiet half.
fn assert_heard_after_the_trough(p: &Project, what: &str) {
    // Room for the whole ring, so that only the quiet rule can end it.
    let long = RenderOptions {
        max_tail_s: 40.0,
        ..opts()
    };
    let (samples, stats) = render_vec(p, &long);
    assert!(peak_at(&samples, 2.5) < 1e-4, "{what}: the quiet half");
    assert!(peak_at(&samples, 4.0) > 1e-3, "{what}: the tail is cut");
    assert!(!stats.tail_capped, "{what}");
}

#[test]
fn a_tail_waits_out_the_quiet_half_of_a_slow_tremolo() {
    let delay = echoed(250.0, 0.9).tracks[0].strip.inserts.remove(0);
    let reverb = InsertModel {
        kind: EffectKind::Reverb,
        params: [("size".to_owned(), 1.0), ("damping".to_owned(), 0.0)].into(),
        ..InsertModel::default()
    };
    assert_heard_after_the_trough(&trembling(delay.clone(), SLOW), "delay");
    assert_heard_after_the_trough(&trembling(reverb, SLOW), "reverb");
    // The same cycle from the tempo: 2/1 at 120 bpm is 4 s.
    let synced = [("sync", 2.0), ("depth", 1.0), ("shape", 2.0)];
    assert_heard_after_the_trough(&trembling(delay, &synced), "synced");
}

#[test]
fn a_tail_waits_out_a_delay_and_a_tremolo_one_after_the_other() {
    // Echoes 3.05 s apart under a 4 s tremolo: the first two fall in its quiet
    // half, so nothing is heard from the end of the range to the third.
    let delay = echoed(3050.0, 0.6).tracks[0].strip.inserts.remove(0);
    let long = RenderOptions {
        max_tail_s: 40.0,
        ..opts()
    };
    let (samples, _) = render_vec(&trembling(delay, SLOW), &long);
    for quiet_s in [3.05, 6.1] {
        assert!(peak_at(&samples, quiet_s) < 1e-3, "trough at {quiet_s} s");
    }
    assert!(peak_at(&samples, 9.15) > 1e-3, "the tail is cut");
}

/// Echoes 3.5 s apart come half a second earlier in a 4 s cycle each time, so
/// three in a row fall in its quiet half and the fourth on its edge.
#[test]
fn a_tail_waits_out_every_echo_that_a_tremolo_hides_in_a_row() {
    let delay = echoed(3500.0, 0.9).tracks[0].strip.inserts.remove(0);
    let long = RenderOptions {
        max_tail_s: 40.0,
        ..opts()
    };
    let (samples, _) = render_vec(&trembling(delay, SLOW), &long);
    for quiet_s in [3.5, 7.0, 10.5] {
        assert!(peak_at(&samples, quiet_s) < 1e-3, "hidden at {quiet_s} s");
    }
    assert!(peak_at(&samples, 17.5) > 1e-3, "the tail is cut");
}

/// The rate, sync, depth and mode may each come from a lane over the knob.
#[test]
fn a_tail_waits_out_a_tremolo_set_by_its_lanes() {
    let delay = echoed(250.0, 0.9).tracks[0].strip.inserts.remove(0);
    let cases: [(&str, f32, f32); 4] = [
        ("rate_hz", 5.0, 0.25),
        ("sync", 0.0, 2.0),
        ("depth", 0.0, 1.0),
        ("mode", 1.0, 0.0),
    ];
    for (key, knob, value) in cases {
        let mut params = SLOW.to_vec();
        params.retain(|(k, _)| *k != key);
        params.push((key, knob));
        if key == "sync" {
            // A fast free rate, so that only the lane's cycle is slow.
            params.retain(|(k, _)| *k != "rate_hz");
        }
        let mut p = trembling(delay.clone(), &params);
        let point = AutoPoint {
            tick: 0,
            value,
            hold: false,
        };
        let lane = AutoLane {
            muted: false,
            points: vec![point],
        };
        let tremolo = &mut p.tracks[0].strip.inserts[1];
        tremolo.automation.insert(key.to_owned(), lane);
        assert_heard_after_the_trough(&p, key);
    }
}
