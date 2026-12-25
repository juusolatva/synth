//! Saved songs of versions 2 to 4 (version 1 is the demo song and the PLAN
//! 7.2 example): each uses what its version is for and saves byte for byte.
//! The golden render pins their sound.

use project::{project_from_ron, project_to_ron};

const FILES: [(u32, &str); 3] = [
    (2, include_str!("fixtures/v2.song.ron")),
    (3, include_str!("fixtures/v3.song.ron")),
    (4, include_str!("fixtures/v4.song.ron")),
];

#[test]
fn a_song_of_each_version_loads_and_saves_byte_for_byte() {
    for (version, text) in FILES {
        let project = project_from_ron(text).expect("an old file loads");
        assert!(text.contains(&format!("version: {version},")));
        assert_eq!(project_to_ron(&project), text, "version {version}");
    }
}
