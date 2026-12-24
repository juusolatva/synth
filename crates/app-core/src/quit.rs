//! Leaving the app: `q`, `:q!`, `Ctrl-c` and termination signals.

use engine::Command;

use crate::action::Action;
use crate::app::App;

impl App {
    /// `q` and, with `discard`, `:q!`, which throws the unsaved changes away
    /// with their recovery file. A take in progress is part of what the
    /// unsaved-changes check sees. `q` refuses while an export runs; `:q!`
    /// cancels it.
    pub(crate) fn quit(&mut self, discard: bool) {
        self.poll_export();
        if self.export_running() && !discard {
            self.set_error("Export running (:export-cancel, or :q! to quit)");
            return;
        }
        self.finish_take();
        if self.dirty && !discard {
            self.set_error("Unsaved changes: :w to save, :q! to quit without saving");
            return;
        }
        if discard {
            self.discard_recovery();
        }
        self.leave();
    }

    /// `Ctrl-c` and a termination signal: quits at once, and keeps unsaved
    /// changes in the recovery file.
    pub(crate) fn quit_keeping(&mut self) {
        // After a quit there is nothing to keep: `:q!` threw it away.
        if self.should_quit {
            return;
        }
        self.poll_export();
        self.apply_pending_drag();
        self.finish_take();
        self.start_last_write();
        self.leave();
    }

    fn leave(&mut self) {
        self.abandon_export();
        self.end_keys_on(|_| true);
        self.outbox.push(Command::Panic);
        self.should_quit = true;
    }

    /// A termination signal (SIGTERM, SIGHUP, SIGINT) or a lost terminal:
    /// quits like `Ctrl-c`, even with unsaved changes, so the engine gets its
    /// `Panic` and fades out before the audio backend is dropped. Then call
    /// [`App::finish_autosave`].
    pub fn terminate(&mut self) {
        self.dispatch(Action::QuitForce);
    }

    #[must_use]
    pub fn should_quit(&self) -> bool {
        self.should_quit
    }
}
