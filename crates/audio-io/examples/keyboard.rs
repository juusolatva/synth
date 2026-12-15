//! Play the synth from the computer keyboard (PLAN.md 6.6, M2 prototype).
//!
//!   cargo run --release -p audio-io --example keyboard -- [--gate-ms MS]
//!       [--no-kitty] [--host NAME] [--device ID] [--buffer FRAMES] [--no-audio]
//!
//! In a terminal with the kitty keyboard protocol (kitty, foot, WezTerm,
//! Ghostty...), key presses and releases map to note-on and note-off, so notes
//! sustain while held and chords work. Elsewhere (or with `--no-kitty`) each
//! press plays a note for a fixed gate, extended while the key auto-repeats.
//! In that mode a key tapped again before its gate ends just extends the note
//! (a terminal cannot tell a re-press from auto-repeat); a shorter `--gate-ms`
//! helps for fast repeated notes.
//!
//! Besides the piano: `1`-`4` wave, `5` mono, `6` legato, `7` glide, `8` noise,
//! `[` `]` filter cutoff (a quarter octave), `,` `.` resonance (0.05), `9` filter
//! mode, `0` LFO-to-cutoff depth (0, 1, 2, 4 octaves), `c` filter-envelope depth
//! (0, 2, 4 octaves), `-` and `=` or `+` fader, space panic. The status line shows them.
//!
//! The terminal is restored on quit, on errors and on panic. A kill signal
//! (SIGTERM, SIGHUP) skips that; run `reset` if the terminal is left raw.

use std::collections::HashMap;
use std::io::{Write, stdout};
use std::time::{Duration, Instant};

use crossterm::event::{
    self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, KeyboardEnhancementFlags,
    PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use crossterm::terminal::{self, supports_keyboard_enhancement};
use engine::{Command, EngineHandle};
use project::ids::{ParamId, strip, synth};

/// Two-row piano layout: `a` is C, the row above holds the black keys. `ö`
/// and `ä` are the same physical keys as `;` and `'` on Nordic layouts.
const LAYOUT: [(char, u8); 20] = [
    ('a', 0),
    ('w', 1),
    ('s', 2),
    ('e', 3),
    ('d', 4),
    ('f', 5),
    ('t', 6),
    ('g', 7),
    ('y', 8),
    ('h', 9),
    ('u', 10),
    ('j', 11),
    ('k', 12),
    ('o', 13),
    ('l', 14),
    ('p', 15),
    (';', 16),
    ('\'', 17),
    ('ö', 16),
    ('ä', 17),
];

/// Lowercases letters, including non-ASCII ones like `Ö`, so Shift and Caps
/// Lock do not change what a key does.
fn fold_case(c: char) -> char {
    let mut lower = c.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(l), None) => l,
        _ => c,
    }
}

const WAVES: [&str; 4] = ["sine", "triangle", "saw", "square"];
const GLIDES_S: [f32; 4] = [0.0, 0.03, 0.1, 0.3];
const MODE_NAMES: [&str; 4] = ["LP", "HP", "BP", "notch"];
/// Octaves of LFO-to-cutoff and of filter-envelope depth that the keys cycle through.
const LFO_CUTOFF_OCTS: [f32; 4] = [0.0, 1.0, 2.0, 4.0];
const ENV_OCTS: [f32; 3] = [0.0, 2.0, 4.0];
const CUTOFF_RANGE_HZ: (f32, f32) = (20.0, 20_000.0);
const RESONANCE_STEP: f32 = 0.05;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NoteAction {
    On(u8),
    Off(u8),
}

/// How key presses become notes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyMode {
    /// Real press and release events (kitty protocol).
    PressRelease,
    /// Presses only: each note lasts this long after the last press or repeat.
    Gate(Duration),
}

/// Keyboard-to-note state: which key holds which note, and gate deadlines.
#[derive(Debug)]
struct Piano {
    mode: KeyMode,
    /// MIDI note of the `a` key.
    base: u8,
    down: HashMap<char, (u8, Option<Instant>)>,
}

impl Piano {
    fn new(mode: KeyMode) -> Self {
        Self {
            mode,
            base: 60,
            down: HashMap::new(),
        }
    }

    fn note_for(&self, key: char) -> Option<u8> {
        let key = fold_case(key);
        LAYOUT
            .iter()
            .find(|(c, _)| *c == key)
            .map(|(_, semis)| self.base.saturating_add(*semis).min(127))
    }

    /// Moves the keyboard by octaves (C1 to C8 on the `a` key). Held notes
    /// keep the pitch they started with.
    fn shift_octave(&mut self, octaves: i8) {
        let base = i16::from(self.base) + 12 * i16::from(octaves);
        self.base = base.clamp(24, 108) as u8;
    }

    fn press(&mut self, key: char, repeat: bool, now: Instant) -> Option<NoteAction> {
        let note = self.note_for(key)?;
        let key = fold_case(key);
        match self.mode {
            KeyMode::PressRelease => {
                if repeat || self.down.contains_key(&key) {
                    return None;
                }
                self.down.insert(key, (note, None));
                Some(NoteAction::On(note))
            }
            KeyMode::Gate(gate) => {
                if let Some((_, deadline)) = self.down.get_mut(&key) {
                    *deadline = Some(now + gate); // auto-repeat keeps it going
                    return None;
                }
                self.down.insert(key, (note, Some(now + gate)));
                Some(NoteAction::On(note))
            }
        }
    }

    fn release(&mut self, key: char) -> Option<NoteAction> {
        let key = fold_case(key);
        if self.mode != KeyMode::PressRelease {
            return None;
        }
        self.down
            .remove(&key)
            .map(|(note, _)| NoteAction::Off(note))
    }

    /// Note-offs for gates that have run out.
    fn expire(&mut self, now: Instant) -> Vec<NoteAction> {
        let mut offs = Vec::new();
        self.down.retain(|_, (note, deadline)| match deadline {
            Some(d) if *d <= now => {
                offs.push(NoteAction::Off(*note));
                false
            }
            _ => true,
        });
        offs.sort_by_key(|a| match a {
            NoteAction::On(n) | NoteAction::Off(n) => *n,
        });
        offs
    }

    fn next_deadline(&self) -> Option<Instant> {
        self.down.values().filter_map(|(_, d)| *d).min()
    }

    /// Forgets every held key (after a panic).
    fn clear(&mut self) {
        self.down.clear();
    }
}

/// Synth settings the example can toggle.
#[derive(Debug)]
struct Settings {
    wave: usize,
    mono: bool,
    legato: bool,
    glide: usize,
    noise: bool,
    fader_db: f32,
    cutoff_hz: f32,
    resonance: f32,
    /// Index into `MODE_NAMES` (the `FilterMode` index).
    filter_mode: usize,
    lfo_cutoff: usize,
    env_depth: usize,
}

impl Default for Settings {
    /// What the default synth patch starts with.
    fn default() -> Self {
        Self {
            wave: 2,
            mono: false,
            legato: false,
            glide: 0,
            noise: false,
            fader_db: 0.0,
            cutoff_hz: 2000.0,
            resonance: 0.2,
            filter_mode: 0,
            lfo_cutoff: 0,
            env_depth: 1,
        }
    }
}

impl Settings {
    fn summary(&self) -> String {
        format!(
            "{} | {} | legato {} | glide {} ms | noise {} | filter {} {:.0} Hz q {:.2} | lfo>cutoff {} oct | env {} oct | fader {:+.0} dB",
            WAVES[self.wave],
            if self.mono { "mono" } else { "poly" },
            if self.legato { "on" } else { "off" },
            (GLIDES_S[self.glide] * 1000.0) as u32,
            if self.noise { "on" } else { "off" },
            MODE_NAMES[self.filter_mode],
            self.cutoff_hz,
            self.resonance,
            LFO_CUTOFF_OCTS[self.lfo_cutoff],
            ENV_OCTS[self.env_depth],
            self.fader_db,
        )
    }
}

/// Restores the terminal on drop, and from the panic hook.
struct TerminalGuard {
    kitty: bool,
}

fn restore(kitty: bool) {
    let mut out = stdout();
    if kitty {
        let _ = crossterm::execute!(out, PopKeyboardEnhancementFlags);
    }
    let _ = terminal::disable_raw_mode();
    let _ = write!(out, "\r\n");
    let _ = out.flush();
}

impl TerminalGuard {
    fn enter(kitty: bool) -> std::io::Result<Self> {
        terminal::enable_raw_mode()?;
        if kitty {
            crossterm::execute!(
                stdout(),
                PushKeyboardEnhancementFlags(
                    KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES
                        | KeyboardEnhancementFlags::REPORT_EVENT_TYPES
                        // Shifted keys arrive as the character they type on
                        // the user's layout (Shift+0 is `=` on a Nordic one),
                        // not as the unshifted key with Shift held.
                        | KeyboardEnhancementFlags::REPORT_ALTERNATE_KEYS
                        | KeyboardEnhancementFlags::REPORT_ALL_KEYS_AS_ESCAPE_CODES
                )
            )?;
        }
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore(kitty);
            previous(info);
        }));
        Ok(Self { kitty })
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        restore(self.kitty);
    }
}

struct Options {
    audio: audio_io::OutputOptions,
    gate: Duration,
    no_kitty: bool,
    no_audio: bool,
}

fn parse_args() -> Result<Options, String> {
    let mut o = Options {
        audio: audio_io::OutputOptions::default(),
        gate: Duration::from_millis(300),
        no_kitty: false,
        no_audio: false,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--gate-ms" => {
                let ms: u64 = value()?.parse().map_err(|e| format!("--gate-ms: {e}"))?;
                o.gate = Duration::from_millis(ms.clamp(20, 5000));
            }
            "--no-kitty" => o.no_kitty = true,
            "--no-audio" => o.no_audio = true,
            "--host" => o.audio.host = Some(value()?),
            "--device" => o.audio.device = Some(value()?),
            "--buffer" => {
                o.audio.buffer_frames =
                    Some(value()?.parse().map_err(|e| format!("--buffer: {e}"))?);
            }
            "-h" | "--help" => {
                return Err("usage: keyboard [--gate-ms MS] [--no-kitty] [--host NAME] [--device ID] [--buffer FRAMES] [--no-audio]".into());
            }
            other => return Err(format!("unknown argument {other}")),
        }
    }
    Ok(o)
}

fn send(handle: &mut EngineHandle, cmd: Command) {
    let _ = handle.send(cmd); // a full queue drops a live note; nothing else to do
}

fn set_synth(handle: &mut EngineHandle, param: u16, value: f32) {
    send(
        handle,
        Command::SetParam {
            id: ParamId::synth(engine::INSTRUMENT_TRACK, param),
            value,
        },
    );
}

fn apply_note(handle: &mut EngineHandle, action: NoteAction) {
    let track = engine::INSTRUMENT_TRACK;
    send(
        handle,
        match action {
            NoteAction::On(pitch) => Command::NoteOn {
                track,
                pitch,
                vel: 100,
            },
            NoteAction::Off(pitch) => Command::NoteOff { track, pitch },
        },
    );
}

#[derive(Debug, PartialEq)]
enum KeyOutcome {
    Note(NoteAction),
    /// A non-piano key press, with letters lowercased (Caps Lock or Shift
    /// still work).
    Control(KeyEvent),
    Nothing,
}

/// Sorts one terminal key event into a note action, a control key or nothing.
fn route_key(piano: &mut Piano, key: KeyEvent, now: Instant) -> KeyOutcome {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let piano_key = match key.code {
        KeyCode::Char(c) if !ctrl => piano.note_for(c).map(|_| c),
        _ => None,
    };
    let action = match (piano_key, key.kind) {
        (Some(c), KeyEventKind::Press | KeyEventKind::Repeat) => {
            piano.press(c, key.kind == KeyEventKind::Repeat, now)
        }
        (Some(c), KeyEventKind::Release) => piano.release(c),
        (None, KeyEventKind::Press) => {
            let mut key = key;
            if let KeyCode::Char(c) = key.code {
                key.code = KeyCode::Char(fold_case(c));
            }
            return KeyOutcome::Control(key);
        }
        (None, _) => None,
    };
    action.map_or(KeyOutcome::Nothing, KeyOutcome::Note)
}

/// Applies a non-piano key. Returns false to quit.
fn control_key(key: KeyEvent, piano: &mut Piano, s: &mut Settings, h: &mut EngineHandle) -> bool {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    match key.code {
        KeyCode::Esc => return false,
        KeyCode::Char('c') if ctrl => return false,
        KeyCode::Char('z') => piano.shift_octave(-1),
        KeyCode::Char('x') => piano.shift_octave(1),
        KeyCode::Char(c @ '1'..='4') => {
            s.wave = c as usize - '1' as usize;
            // All three oscillators, so the sub an octave down follows too.
            for osc in 0..synth::OSCS {
                set_synth(h, synth::osc(osc, synth::OSC_WAVE), s.wave as f32);
            }
        }
        KeyCode::Char('5') => {
            s.mono = !s.mono;
            set_synth(h, synth::VOICES, if s.mono { 1.0 } else { 16.0 });
        }
        KeyCode::Char('6') => {
            s.legato = !s.legato;
            set_synth(h, synth::LEGATO, f32::from(u8::from(s.legato)));
        }
        KeyCode::Char('7') => {
            s.glide = (s.glide + 1) % GLIDES_S.len();
            set_synth(h, synth::GLIDE_S, GLIDES_S[s.glide]);
        }
        KeyCode::Char('8') => {
            s.noise = !s.noise;
            set_synth(h, synth::NOISE_LEVEL, if s.noise { 0.15 } else { 0.0 });
        }
        KeyCode::Char(c @ ('[' | ']')) => {
            let quarter_octave = if c == '[' { -0.25f32 } else { 0.25 };
            s.cutoff_hz =
                (s.cutoff_hz * quarter_octave.exp2()).clamp(CUTOFF_RANGE_HZ.0, CUTOFF_RANGE_HZ.1);
            set_synth(h, synth::FILTER_CUTOFF_HZ, s.cutoff_hz);
        }
        KeyCode::Char(c @ (',' | '.')) => {
            let step = if c == ',' {
                -RESONANCE_STEP
            } else {
                RESONANCE_STEP
            };
            s.resonance = ((s.resonance + step) / RESONANCE_STEP).round() * RESONANCE_STEP;
            s.resonance = s.resonance.clamp(0.0, dsp::svf::MAX_RESONANCE);
            set_synth(h, synth::FILTER_RESONANCE, s.resonance);
        }
        KeyCode::Char('9') => {
            s.filter_mode = (s.filter_mode + 1) % MODE_NAMES.len();
            set_synth(h, synth::FILTER_MODE, s.filter_mode as f32);
        }
        KeyCode::Char('0') => {
            s.lfo_cutoff = (s.lfo_cutoff + 1) % LFO_CUTOFF_OCTS.len();
            set_synth(h, synth::LFO_TO_CUTOFF_OCT, LFO_CUTOFF_OCTS[s.lfo_cutoff]);
        }
        KeyCode::Char('c') => {
            s.env_depth = (s.env_depth + 1) % ENV_OCTS.len();
            set_synth(h, synth::FILTER_ENV_OCT, ENV_OCTS[s.env_depth]);
        }
        KeyCode::Char('-') | KeyCode::Char('=') | KeyCode::Char('+') => {
            let step = if key.code == KeyCode::Char('-') {
                -3.0
            } else {
                3.0
            };
            s.fader_db = (s.fader_db + step).clamp(-60.0, 6.0);
            send(
                h,
                Command::SetParam {
                    id: ParamId::master(strip::FADER_DB),
                    value: s.fader_db,
                },
            );
        }
        KeyCode::Char(' ') => {
            send(h, Command::Panic);
            piano.clear();
        }
        _ => {}
    }
    true
}

fn status_line(piano: &Piano, s: &Settings, h: &EngineHandle) -> String {
    let peak = dsp::db::gain_to_db(h.shared.take_master_peak());
    format!(
        "\r\x1b[2Koctave C{} | {} | peak {:>5.1} dBFS | cpu {:>4.1}% | xruns {}",
        i32::from(piano.base) / 12 - 1,
        s.summary(),
        peak,
        h.shared.take_cpu_load() * 100.0,
        h.shared.xruns(),
    )
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let opts = parse_args()?;
    // Keep the stream (or the unused engine) alive until the end.
    let (_output, _engine, mut handle) = if opts.no_audio {
        let (engine, handle) = engine::Engine::new(engine::EngineConfig {
            sample_rate: 48_000,
        });
        (None, Some(engine), handle)
    } else {
        let (output, handle) = audio_io::open(&opts.audio)?;
        println!("stream: {}", output.info());
        (Some(output), None, handle)
    };

    // Asks the terminal; times out after a moment where there is no answer.
    let kitty = !opts.no_kitty && supports_keyboard_enhancement().unwrap_or(false);
    let mode = if kitty {
        KeyMode::PressRelease
    } else {
        KeyMode::Gate(opts.gate)
    };
    println!(
        "keys: a w s e d f t g y h u j k o l p ; ' play | z x octave | 1-4 wave | 5 mono | 6 legato | 7 glide | 8 noise | [ ] cutoff | , . resonance | 9 filter mode | 0 lfo>cutoff | c env depth | - = + fader | space panic | Esc quit"
    );
    match mode {
        KeyMode::PressRelease => println!("kitty keyboard protocol: notes sustain while held"),
        KeyMode::Gate(g) => println!(
            "no key-release events here: each note plays for {} ms (extended by key repeat; --gate-ms)",
            g.as_millis()
        ),
    }

    let guard = TerminalGuard::enter(kitty)?;
    if std::env::var_os("SYNTH_SMOKE_PANIC").is_some() && cfg!(debug_assertions) {
        panic!("smoke-test panic");
    }
    let mut piano = Piano::new(mode);
    let mut settings = Settings::default();
    let mut out = stdout();
    let mut last_status = Instant::now()
        .checked_sub(Duration::from_secs(1))
        .unwrap_or_else(Instant::now);
    'run: loop {
        let now = Instant::now();
        let wait = piano
            .next_deadline()
            .map_or(Duration::from_millis(50), |d| {
                d.saturating_duration_since(now)
            })
            .min(Duration::from_millis(50));
        if event::poll(wait)? {
            while event::poll(Duration::ZERO)? {
                let Event::Key(key) = event::read()? else {
                    continue;
                };
                match route_key(&mut piano, key, Instant::now()) {
                    KeyOutcome::Note(a) => apply_note(&mut handle, a),
                    KeyOutcome::Control(key) => {
                        if !control_key(key, &mut piano, &mut settings, &mut handle) {
                            break 'run;
                        }
                    }
                    KeyOutcome::Nothing => {}
                }
            }
        }
        for a in piano.expire(Instant::now()) {
            apply_note(&mut handle, a);
        }
        if last_status.elapsed() >= Duration::from_millis(100) {
            write!(out, "{}", status_line(&piano, &settings, &handle))?;
            out.flush()?;
            last_status = Instant::now();
        }
    }
    send(&mut handle, Command::Panic);
    std::thread::sleep(Duration::from_millis(60)); // let the fade finish
    drop(guard);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_is_a_chromatic_run_from_c() {
        let p = Piano::new(KeyMode::PressRelease);
        let notes: Vec<u8> = "awsedftgyhujkol"
            .chars()
            .map(|c| p.note_for(c).unwrap())
            .collect();
        assert_eq!(notes, (60..75).collect::<Vec<_>>());
        assert_eq!(p.note_for('A'), Some(60), "caps lock or shift still plays");
        assert_eq!(p.note_for(';'), Some(76));
        assert_eq!(p.note_for('\''), Some(77));
        assert_eq!(p.note_for('ö'), Some(76), "Nordic layouts: same key as ;");
        assert_eq!(p.note_for('Ä'), Some(77));
        assert_eq!(p.note_for('q'), None);
        assert_eq!(p.note_for('z'), None, "z and x are octave keys");
    }

    #[test]
    fn octave_shift_is_clamped_and_held_notes_keep_their_pitch() {
        let now = Instant::now();
        let mut p = Piano::new(KeyMode::PressRelease);
        assert_eq!(p.press('a', false, now), Some(NoteAction::On(60)));
        p.shift_octave(1);
        assert_eq!(
            p.release('a'),
            Some(NoteAction::Off(60)),
            "off for the note that started"
        );
        assert_eq!(p.press('a', false, now), Some(NoteAction::On(72)));
        for _ in 0..10 {
            p.shift_octave(1);
        }
        assert_eq!(p.base, 108);
        assert_eq!(p.note_for('\''), Some(125));
        for _ in 0..20 {
            p.shift_octave(-1);
        }
        assert_eq!(p.base, 24);
    }

    #[test]
    fn press_release_mode() {
        let now = Instant::now();
        let mut p = Piano::new(KeyMode::PressRelease);
        assert_eq!(p.press('a', false, now), Some(NoteAction::On(60)));
        assert_eq!(p.press('a', true, now), None, "repeats are ignored");
        assert_eq!(p.press('a', false, now), None, "already down");
        assert_eq!(p.press('d', false, now), Some(NoteAction::On(64)), "chords");
        assert_eq!(p.release('a'), Some(NoteAction::Off(60)));
        assert_eq!(p.release('a'), None);
        assert_eq!(p.expire(now + Duration::from_secs(60)), vec![], "no gates");
        assert_eq!(p.next_deadline(), None);
        assert_eq!(p.release('d'), Some(NoteAction::Off(64)));
    }

    #[test]
    fn gate_mode_extends_on_repeat_and_expires() {
        let t0 = Instant::now();
        let gate = Duration::from_millis(300);
        let mut p = Piano::new(KeyMode::Gate(gate));
        assert_eq!(p.press('a', false, t0), Some(NoteAction::On(60)));
        assert_eq!(p.press('s', false, t0), Some(NoteAction::On(62)));
        assert_eq!(p.release('a'), None, "no release events in gate mode");
        // Auto-repeat of `a` at 200 ms pushes its gate to 500 ms.
        assert_eq!(p.press('a', false, t0 + Duration::from_millis(200)), None);
        assert_eq!(p.next_deadline(), Some(t0 + gate));
        assert_eq!(p.expire(t0 + Duration::from_millis(299)), vec![]);
        assert_eq!(p.expire(t0 + gate), vec![NoteAction::Off(62)]);
        assert_eq!(p.expire(t0 + Duration::from_millis(499)), vec![]);
        assert_eq!(
            p.expire(t0 + Duration::from_millis(500)),
            vec![NoteAction::Off(60)]
        );
        // After expiry, a new press is a new note.
        assert_eq!(
            p.press('a', false, t0 + Duration::from_secs(1)),
            Some(NoteAction::On(60))
        );
    }

    fn key(code: KeyCode, modifiers: KeyModifiers, kind: KeyEventKind) -> KeyEvent {
        let mut k = KeyEvent::new(code, modifiers);
        k.kind = kind;
        k
    }

    #[test]
    fn routing_terminal_keys() {
        use KeyEventKind::{Press, Release, Repeat};
        let none = KeyModifiers::NONE;
        let now = Instant::now();
        let mut p = Piano::new(KeyMode::PressRelease);
        let r = |p: &mut Piano, k| route_key(p, k, now);
        assert_eq!(
            r(&mut p, key(KeyCode::Char('a'), none, Press)),
            KeyOutcome::Note(NoteAction::On(60))
        );
        assert_eq!(
            r(&mut p, key(KeyCode::Char('a'), none, Repeat)),
            KeyOutcome::Nothing
        );
        assert_eq!(
            r(&mut p, key(KeyCode::Char('a'), none, Release)),
            KeyOutcome::Note(NoteAction::Off(60))
        );
        // Caps Lock: control letters arrive lowercased.
        assert_eq!(
            r(&mut p, key(KeyCode::Char('X'), KeyModifiers::SHIFT, Press)),
            KeyOutcome::Control(key(KeyCode::Char('x'), KeyModifiers::SHIFT, Press))
        );
        // Ctrl-A is not a note; control-key releases do nothing.
        let ctrl_a = key(KeyCode::Char('a'), KeyModifiers::CONTROL, Press);
        assert_eq!(r(&mut p, ctrl_a), KeyOutcome::Control(ctrl_a));
        assert_eq!(
            r(&mut p, key(KeyCode::Char('z'), none, Release)),
            KeyOutcome::Nothing
        );
        assert_eq!(
            r(&mut p, key(KeyCode::Esc, none, Press)),
            KeyOutcome::Control(key(KeyCode::Esc, none, Press))
        );
    }

    #[test]
    fn control_keys_send_commands_and_quit() {
        let (_engine, mut h) = engine::Engine::new(engine::EngineConfig {
            sample_rate: 48_000,
        });
        let mut p = Piano::new(KeyMode::PressRelease);
        let mut s = Settings::default();
        let press = |c| key(KeyCode::Char(c), KeyModifiers::NONE, KeyEventKind::Press);
        assert!(control_key(press('1'), &mut p, &mut s, &mut h));
        assert_eq!((s.wave, h.queued()), (0, 3), "all three oscillators");
        assert!(control_key(press('5'), &mut p, &mut s, &mut h));
        assert!(s.mono);
        assert!(control_key(press('x'), &mut p, &mut s, &mut h));
        assert_eq!(p.base, 72);
        assert!(control_key(press('='), &mut p, &mut s, &mut h));
        assert_eq!(s.fader_db, 3.0);
        assert!(control_key(press('+'), &mut p, &mut s, &mut h));
        assert_eq!(
            s.fader_db, 6.0,
            "`+` raises the fader too (its own key on Nordic layouts)"
        );
        assert!(control_key(press('-'), &mut p, &mut s, &mut h));
        assert_eq!(s.fader_db, 3.0);
        let before = h.queued();
        for c in [']', ']', '[', ',', '.', '.', '9', '0', 'c'] {
            assert!(control_key(press(c), &mut p, &mut s, &mut h));
        }
        assert_eq!(h.queued(), before + 9, "one command per key");
        assert!((s.cutoff_hz - 2000.0 * 0.25f32.exp2()).abs() < 0.1);
        assert!((s.resonance - 0.25).abs() < 1e-5);
        assert_eq!((s.filter_mode, s.lfo_cutoff, s.env_depth), (1, 1, 2));
        for _ in 0..80 {
            control_key(press('['), &mut p, &mut s, &mut h);
            control_key(press(','), &mut p, &mut s, &mut h);
        }
        assert_eq!((s.cutoff_hz, s.resonance), (20.0, 0.0), "clamped");
        for _ in 0..100 {
            control_key(press(']'), &mut p, &mut s, &mut h);
            control_key(press('.'), &mut p, &mut s, &mut h);
        }
        assert_eq!(s.cutoff_hz, 20_000.0);
        assert_eq!(s.resonance, dsp::svf::MAX_RESONANCE);
        assert!(!control_key(
            key(
                KeyCode::Char('c'),
                KeyModifiers::CONTROL,
                KeyEventKind::Press
            ),
            &mut p,
            &mut s,
            &mut h
        ));
        assert!(!control_key(
            key(KeyCode::Esc, KeyModifiers::NONE, KeyEventKind::Press),
            &mut p,
            &mut s,
            &mut h
        ));
    }

    #[test]
    fn clear_forgets_held_keys() {
        let mut p = Piano::new(KeyMode::Gate(Duration::from_millis(300)));
        let now = Instant::now();
        p.press('a', false, now);
        p.clear();
        assert_eq!(p.next_deadline(), None);
        assert_eq!(p.press('a', false, now), Some(NoteAction::On(60)));
    }
}
