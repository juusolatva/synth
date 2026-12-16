//! A scripted [`AudioBackend`] and a rig that plays the audio thread, so the
//! recovery tests run without a sound device.

use std::collections::VecDeque;
use std::sync::{Arc, Weak};

use engine::{Engine, EngineConfig, EngineShared, StreamErrorCode};
use project::Project;

use crate::view::AudioView;
use crate::{App, AudioBackend, Fallback, OpenedAudio};

use super::press;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Ev {
    Open(Fallback),
    Close,
}

/// One entry per `open` attempt (also failed ones) and per `close` call.
pub(super) struct FakeBackend {
    /// Results of the next `open` calls; an empty script opens at 48 kHz.
    pub script: VecDeque<Result<u32, String>>,
    /// The live stream's engine, dropped by `close` like a cpal stream's.
    pub engine: Option<Engine>,
    pub rate: u32,
    pub log: Vec<(u64, Ev)>,
    pub now: u64,
    /// Whether the audio thread runs; off simulates a stream that stalls.
    pub render: bool,
    /// Per `close`: whether the app still held the old handle at that moment.
    pub handle_alive_at_close: Vec<bool>,
    shared: Weak<EngineShared>,
}

impl FakeBackend {
    pub fn new(script: impl IntoIterator<Item = Result<u32, String>>) -> Self {
        Self {
            script: script.into_iter().collect(),
            engine: None,
            rate: 48_000,
            log: Vec::new(),
            now: 0,
            render: true,
            handle_alive_at_close: Vec::new(),
            shared: Weak::new(),
        }
    }

    pub fn events(&self) -> Vec<Ev> {
        self.log.iter().map(|(_, e)| *e).collect()
    }

    pub fn opens(&self) -> usize {
        self.log
            .iter()
            .filter(|(_, e)| matches!(e, Ev::Open(_)))
            .count()
    }

    pub fn closes(&self) -> usize {
        self.log.iter().filter(|(_, e)| *e == Ev::Close).count()
    }

    /// Timestamps of every `open` attempt.
    pub fn open_times(&self) -> Vec<u64> {
        self.log
            .iter()
            .filter(|(_, e)| matches!(e, Ev::Open(_)))
            .map(|(t, _)| *t)
            .collect()
    }

    /// The fallbacks of every `open` attempt, in order.
    pub fn fallbacks(&self) -> Vec<Fallback> {
        self.log
            .iter()
            .filter_map(|(_, e)| match e {
                Ev::Open(f) => Some(*f),
                Ev::Close => None,
            })
            .collect()
    }

    fn process_one_ms(&mut self) {
        let frames = usize::try_from(self.rate / 1000).unwrap();
        if let (true, Some(engine)) = (self.render, &mut self.engine) {
            engine.process(&mut vec![0.0; frames * 2]);
        }
    }
}

impl AudioBackend for FakeBackend {
    fn open(&mut self, fallback: Fallback) -> Result<OpenedAudio, String> {
        assert!(self.engine.is_none(), "open before close");
        self.log.push((self.now, Ev::Open(fallback)));
        let rate = self.script.pop_front().unwrap_or(Ok(48_000))?;
        let (engine, handle) = Engine::bare(EngineConfig { sample_rate: rate });
        self.rate = rate;
        self.shared = Arc::downgrade(&handle.shared);
        self.engine = Some(engine);
        Ok(OpenedAudio {
            handle,
            label: format!("fake {rate} Hz"),
        })
    }

    fn close(&mut self) {
        self.log.push((self.now, Ev::Close));
        self.handle_alive_at_close
            .push(self.shared.upgrade().is_some());
        self.engine = None;
    }
}

/// `n` failed opens.
pub(super) fn fails(n: usize) -> impl Iterator<Item = Result<u32, String>> {
    std::iter::repeat_n(Err("gone".to_owned()), n)
}

/// An app, its fake backend and a fake clock (1 ms per step).
pub(super) struct Rig {
    pub app: App,
    pub fake: FakeBackend,
    pub now: u64,
}

impl Rig {
    /// An app attached to the first scripted stream (48 kHz when `script` is empty).
    pub fn start(project: Project, script: impl IntoIterator<Item = Result<u32, String>>) -> Self {
        let mut fake = FakeBackend::new(script);
        let opened = fake.open(Fallback::Requested).unwrap();
        let mut app = App::with_project(project, None);
        app.attach_audio(opened.handle, opened.label);
        Self { app, fake, now: 0 }
    }

    /// An app without a stream (a startup failure, or `--no-audio`).
    pub fn without_stream(app: App, script: impl IntoIterator<Item = Result<u32, String>>) -> Self {
        Self {
            app,
            fake: FakeBackend::new(script),
            now: 0,
        }
    }

    /// Advances the clock one ms: UI frame, supervision, then the audio thread.
    pub fn step(&mut self) {
        self.begin_step();
        self.fake.process_one_ms();
    }

    /// The UI half of a step (the audio thread has not run yet).
    pub fn begin_step(&mut self) {
        self.now += 1;
        self.fake.now = self.now;
        self.app.tick(self.now);
        self.app.supervise_audio(&mut self.fake);
    }

    pub fn run(&mut self, ms: u64) {
        for _ in 0..ms {
            self.step();
        }
    }

    pub fn run_until(&mut self, limit_ms: u64, mut done: impl FnMut(&Self) -> bool) {
        for _ in 0..limit_ms {
            if done(self) {
                return;
            }
            self.step();
        }
        panic!("condition not reached within {limit_ms} ms");
    }

    pub fn press(&mut self, chord: &str) {
        press(&mut self.app, chord);
    }

    pub fn audio_view(&self) -> AudioView {
        self.app.view().audio
    }

    pub fn is_running(&self) -> bool {
        matches!(self.audio_view(), AudioView::Running { .. })
    }

    pub fn is_recovering(&self) -> bool {
        matches!(self.audio_view(), AudioView::Recovering { .. })
    }

    /// The live handle's shared state.
    pub fn shared(&self) -> Arc<EngineShared> {
        match &self.app.audio {
            crate::app::AudioState::Running(a) => a.handle.shared.clone(),
            other => panic!("not running: {other:?}"),
        }
    }

    /// Sends a command straight to the live engine, as the app would, and
    /// lets the audio thread take it.
    pub fn send(&mut self, cmd: engine::Command) {
        if let crate::app::AudioState::Running(a) = &mut self.app.audio {
            a.handle.send(cmd).unwrap();
        }
        self.run(3);
    }

    /// The simulated error callback of the live stream.
    pub fn raise(&self, code: StreamErrorCode) {
        self.shared().set_stream_error(code);
    }

    pub fn unplug(&self) {
        self.raise(StreamErrorCode::DeviceNotAvailable);
    }

    pub fn playhead(&self) -> i64 {
        self.shared().playhead_ticks()
    }

    pub fn engine(&self) -> &Engine {
        self.fake.engine.as_ref().expect("a live stream")
    }

    /// Runs until a rebuild has finished (`opens` attempts so far, and running).
    pub fn run_until_rebuilt(&mut self, opens: usize) {
        self.run_until(120_000, |r| r.fake.opens() >= opens && r.is_running());
    }

    /// The statusline message, if one is showing.
    pub fn status(&self) -> Option<String> {
        self.app.view().status_message
    }
}
