//! Random sessions of editing, saving, replacing the song, quitting and
//! crashing. After a crash the next start offers exactly what was last written
//! to the recovery file; after a clean end there is none.

use std::path::{Path, PathBuf};

use project::{Project, load_project};
use proptest::prelude::*;

use super::autosave::{DELAY, Desk, config};
use super::press;
use crate::{App, default_song};

#[derive(Debug, Clone, Copy)]
enum Step {
    Bpm(u32),
    /// A note put in or taken out at the cursor.
    Note,
    Undo,
    /// Frames of the frontend, this long after the last ones.
    Tick(u64),
    /// `:w`, which needs a name.
    Save,
    /// `:w! PATH`, to the desk's song or the other one.
    SaveAs(bool),
    /// `:e!`, which needs a name.
    Reload,
    New,
    /// `:q!`, and the next start.
    Discard,
    /// The app goes without a word, and the next start.
    Crash,
}

fn step() -> impl Strategy<Value = Step> {
    let wait = prop::sample::select(vec![1, DELAY - 1, DELAY, DELAY, 3 * DELAY]);
    prop_oneof![
        // Few tempos, so that a written song is often the saved one again.
        4 => prop::sample::select(vec![90, 120, 150]).prop_map(Step::Bpm),
        1 => Just(Step::Note),
        2 => Just(Step::Undo),
        8 => wait.prop_map(Step::Tick),
        1 => Just(Step::Save),
        1 => any::<bool>().prop_map(Step::SaveAs),
        1 => Just(Step::Reload),
        1 => Just(Step::New),
        1 => Just(Step::Discard),
        4 => Just(Step::Crash),
    ]
}

/// Single steps, and now and then a change that is written, lost in a crash
/// and recovered, with what then lets go of the file. By single steps a run
/// rarely gets there.
fn steps() -> impl Strategy<Value = Vec<Step>> {
    let then = prop::sample::select(vec![
        Step::Save,
        Step::SaveAs(true),
        Step::Reload,
        Step::New,
    ]);
    let recovered = (prop::sample::select(vec![90, 150]), then)
        .prop_map(|(bpm, then)| vec![Step::Bpm(bpm), Step::Tick(DELAY), Step::Crash, then]);
    let run = prop_oneof![
        12 => step().prop_map(|step| vec![step]),
        1 => recovered,
    ];
    prop::collection::vec(run, 1..25).prop_map(|runs| runs.concat())
}

/// A desk, and what its one recovery file should hold.
struct Session {
    desk: Desk,
    file: Option<Project>,
}

impl Session {
    fn new(named: bool) -> Self {
        let desk = if named {
            Desk::named("sessions")
        } else {
            Desk::untitled("sessions")
        };
        Self { desk, file: None }
    }

    fn run(&mut self, step: Step) -> Result<(), TestCaseError> {
        match step {
            Step::Bpm(bpm) => self.desk.edit(bpm),
            Step::Note => press(&mut self.desk.app, "enter"),
            Step::Undo => press(&mut self.desk.app, "u"),
            Step::Tick(ms) => self.tick(ms)?,
            Step::Save => self.save("w".to_owned()),
            Step::SaveAs(other) => {
                let path = if other {
                    self.desk.file("other.song.ron")
                } else {
                    self.desk.song.clone()
                };
                self.save(format!("w! {}", path.display()));
            }
            Step::Reload => self.replace("e!", self.path().is_some()),
            Step::New => self.replace("new!", true),
            Step::Discard => {
                self.quit()?;
                self.restart()?;
            }
            Step::Crash => self.restart()?,
        }
        prop_assert_eq!(self.desk.app.view().question, None);
        self.check_files()
    }

    fn path(&self) -> Option<PathBuf> {
        self.desk.app.song_path().map(Path::to_path_buf)
    }

    /// A write that starts is waited for. After a whole delay every unsaved
    /// change is in the file.
    fn tick(&mut self, ms: u64) -> Result<(), TestCaseError> {
        self.desk.after(ms);
        if self.desk.app.autosave_running() {
            self.desk.app.join_autosave();
            self.file = Some(self.desk.app.project.clone());
        }
        if ms >= DELAY && self.desk.app.is_dirty() {
            prop_assert_eq!(self.file.as_ref(), Some(&self.desk.app.project));
        }
        Ok(())
    }

    fn save(&mut self, line: String) {
        let can = line != "w" || self.path().is_some();
        self.desk.command(&line);
        if can {
            self.file = None;
        }
    }

    fn replace(&mut self, line: &str, can: bool) {
        self.desk.command(line);
        if can {
            self.file = None;
        }
    }

    fn quit(&mut self) -> Result<(), TestCaseError> {
        self.desk.command("q!");
        prop_assert!(self.desk.app.should_quit());
        self.file = None;
        self.check_files()
    }

    /// The next start on the song the app before it had, which is recovered
    /// if it is asked about.
    fn restart(&mut self) -> Result<(), TestCaseError> {
        let path = self.path();
        let song = path
            .as_deref()
            .map_or_else(default_song, |p| load_project(p).unwrap());
        // A file that holds nothing new is removed without a question.
        let offered = self.file.take().filter(|written| *written != song);
        self.desk.app = App::with_project(song.clone(), path);
        let state = self.desk.file("state");
        self.desk.app.init_autosave(config(Some(state)));
        self.desk.now = 0;
        self.desk.app.check_recovery();
        let asked = self.desk.app.view().question.is_some();
        prop_assert_eq!(asked, offered.is_some());
        if asked {
            press(&mut self.desk.app, "enter");
        }
        prop_assert_eq!(&self.desk.app.project, offered.as_ref().unwrap_or(&song));
        prop_assert_eq!(self.desk.app.is_dirty(), asked);
        self.file = offered;
        Ok(())
    }

    fn check_files(&self) -> Result<(), TestCaseError> {
        let found: Vec<Project> = self
            .desk
            .files()
            .iter()
            .map(|file| load_project(file).unwrap())
            .collect();
        prop_assert_eq!(found, Vec::from_iter(self.file.clone()));
        Ok(())
    }
}

proptest! {
    // Few cases: every write is synced to disk.
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn a_crash_loses_only_what_was_not_written_and_a_clean_end_leaves_nothing(
        named in any::<bool>(),
        steps in steps(),
    ) {
        let mut session = Session::new(named);
        for step in steps {
            session.run(step)?;
        }
        session.quit()?;
    }
}
