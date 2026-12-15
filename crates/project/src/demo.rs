//! The embedded demo song (`songs/demo.song.ron`): eight bars on the Warm Pad
//! preset, one track in slot 0 (until M8 only slot 0 sounds), with a loop over
//! bars 3 to 6. Two patterns are reused by four clips, one of them with a
//! non-zero offset, and both patterns carry swing.

use crate::file::project_from_ron;
use crate::model::Project;

/// The song file, embedded at build time.
pub const DEMO_SONG_RON: &str = include_str!("../../../songs/demo.song.ron");

/// The demo song, parsed and validated. Panics only if the embedded file is
/// broken, which a test guards against.
#[must_use]
pub fn demo_song() -> Project {
    project_from_ron(DEMO_SONG_RON).unwrap_or_else(|e| panic!("the demo song is broken: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile::compile_all;
    use crate::file::project_to_ron;
    use crate::ids::Slot;
    use crate::timing::PPQ;

    #[test]
    fn demo_song_is_canonical() {
        assert_eq!(project_to_ron(&demo_song()), DEMO_SONG_RON);
    }

    #[test]
    fn demo_song_has_the_promised_shape() {
        let p = demo_song();
        assert_eq!(p.tracks.len(), 1);
        assert_eq!(p.tracks[0].slot, Slot(0));
        assert_eq!(p.patterns.len(), 2);
        assert_eq!(p.tracks[0].clips.len(), 4);
        assert!(p.tracks[0].clips.iter().any(|c| c.offset != 0));
        assert!(p.patterns.iter().all(|pat| pat.swing > 0.0));
        let l = p.loop_region.expect("a loop");
        assert!(l.end > l.start);
        let score = compile_all(&p, 48_000);
        assert_eq!(score.song_end, 8 * 4 * PPQ);
        assert!(
            score.tracks[0]
                .as_ref()
                .is_some_and(|t| !t.events.is_empty())
        );
        assert!(score.tracks[1..].iter().all(Option::is_none));
    }
}
