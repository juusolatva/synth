//! The song a new session starts with.

use project::ids::{PatchId, PatternId, TrackId};
use project::model::{Clip, InstrumentRef, LoopRegion, Pattern, Project, Track};
use project::patch::PatchSpec;
use project::timing::bar_ticks;
use project::validate::validate_and_normalize;

/// Name of the plain default patch (also the first entry of the patch picker).
pub const INIT_PATCH_NAME: &str = "Init";

/// Reads a `*.song.ron` file for [`crate::App::with_project`]. The error is a
/// message fit to print (it names the problem, not the path).
pub fn load_song(path: &std::path::Path) -> Result<Project, String> {
    project::load_project(path).map_err(|e| e.to_string())
}

/// Bars in the pattern of a new song (`:bars N` changes it).
pub const DEFAULT_PATTERN_BARS: i64 = 4;

/// "Untitled": 120 bpm, 4/4, one patch ("Init"), one track in slot 0 using it,
/// one empty pattern of [`DEFAULT_PATTERN_BARS`] bars, one clip over it and a
/// loop around the clip.
#[must_use]
pub fn default_song() -> Project {
    let bar = bar_ticks(4, 4) * DEFAULT_PATTERN_BARS;
    let mut project = Project::default();
    project.meta.title = "Untitled".to_owned();
    project.patches.push(PatchSpec {
        id: PatchId(1),
        name: INIT_PATCH_NAME.to_owned(),
        ..PatchSpec::default()
    });
    project.patterns.push(Pattern {
        id: PatternId(1),
        name: "Pattern 1".to_owned(),
        length: bar,
        ..Pattern::default()
    });
    project.tracks.push(Track {
        id: TrackId(1),
        name: "Track 1".to_owned(),
        instrument: InstrumentRef::Synth(PatchId(1)),
        clips: vec![Clip {
            pattern: PatternId(1),
            start: 0,
            length: bar,
            ..Clip::default()
        }],
        ..Track::default()
    });
    project.loop_region = Some(LoopRegion { start: 0, end: bar });
    project.recompute_next_id();
    validate_and_normalize(&mut project)
        .unwrap_or_else(|problems| panic!("the default song is invalid: {problems:?}"));
    project
}

#[cfg(test)]
mod tests {
    use super::*;
    use project::file::{project_from_ron, project_to_ron};
    use project::ids::Slot;

    #[test]
    fn load_song_reports_a_missing_file() {
        let path = std::env::temp_dir().join("synth-no-such-file.song.ron");
        let err = load_song(&path).unwrap_err();
        assert!(err.contains("cannot read"), "{err}");
    }

    #[test]
    fn the_default_song_has_the_promised_shape() {
        let p = default_song();
        assert_eq!(p.meta.title, "Untitled");
        assert_eq!(p.timing.tempo.len(), 1);
        assert_eq!(p.timing.tempo[0].bpm, 120.0);
        assert_eq!(p.timing.time_signature, (4, 4));
        assert_eq!(p.patches.len(), 1);
        assert_eq!(p.patches[0].name, "Init");
        assert_eq!(p.patches[0].id, PatchId(1));
        assert_eq!(p.tracks.len(), 1);
        assert_eq!(p.tracks[0].name, "Track 1");
        assert_eq!(p.tracks[0].slot, Slot(0));
        assert_eq!(p.tracks[0].instrument, InstrumentRef::Synth(PatchId(1)));
        assert_eq!(p.patterns.len(), 1);
        assert_eq!(p.patterns[0].id, PatternId(1));
        assert_eq!(p.patterns[0].length, 4 * 3840);
        assert!(p.patterns[0].notes.is_empty());
        assert_eq!(p.tracks[0].clips.len(), 1);
        assert_eq!(p.tracks[0].clips[0].length, 4 * 3840);
        assert_eq!(
            p.loop_region,
            Some(LoopRegion {
                start: 0,
                end: 4 * 3840
            })
        );
        assert!(p.next_id > 1);
    }

    #[test]
    fn the_default_song_saves_and_loads() {
        let p = default_song();
        assert_eq!(project_from_ron(&project_to_ron(&p)).unwrap(), p);
    }
}
