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
//! (0, 2, 4 octaves), `-` and `=` or `+` fader, space panic. `v` loads the next
//! preset (Init, then the factory presets in the order of the program's sound list,
//! without those that have effects) with a live `SetPatch`; the other keys
//! then continue from that preset's values (a value that is not one of a key's steps is shown as it is, and the
//! next press goes to the next step above it). The status line shows all of it.
//!
//! The terminal is restored on quit, on errors and on panic. A kill signal
//! (SIGTERM, SIGHUP) skips that; run `reset` if the terminal is left raw.

use std::io::{Write, stdout};
use std::time::{Duration, Instant};

use crossterm::event::{
    self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, KeyboardEnhancementFlags,
    PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use crossterm::terminal::{self, supports_keyboard_enhancement};
use engine::synth::{SynthPatch, compile_patch};
use engine::{Command, EngineHandle, PatchSwap, StreamErrorCode};
use project::ids::{ParamId, strip, synth};

mod piano;
use piano::{KeyMode, NoteAction, Piano, fold_case};

const WAVES: [&str; 4] = ["sine", "triangle", "saw", "square"];
const GLIDES_S: [f32; 4] = [0.0, 0.03, 0.1, 0.3];
/// Voice count of the poly setting (the `5` key toggles mono against it).
const POLY_VOICES: f32 = 16.0;
const NOISE_ON_LEVEL: f32 = 0.15;
const MODE_NAMES: [&str; 4] = ["LP", "HP", "BP", "notch"];
/// Octaves of LFO-to-cutoff and of filter-envelope depth that the keys cycle through.
const LFO_CUTOFF_OCTS: [f32; 4] = [0.0, 1.0, 2.0, 4.0];
const ENV_OCTS: [f32; 3] = [0.0, 2.0, 4.0];
const CUTOFF_RANGE_HZ: (f32, f32) = (20.0, 20_000.0);
const RESONANCE_STEP: f32 = 0.05;

/// The next entry of `steps` above `current`, or the first one. A preset
/// value that is between steps (2.5 octaves) moves up to the next step.
fn next_step(current: f32, steps: &[f32]) -> f32 {
    steps
        .iter()
        .copied()
        .find(|&s| s > current + 1e-4)
        .unwrap_or(steps[0])
}

/// Synth settings the example can toggle. Always mirrors the engine's patch:
/// it starts from the default patch and is re-derived on a preset change.
#[derive(Debug, Clone, PartialEq)]
struct Settings {
    wave: usize,
    mono: bool,
    legato: bool,
    glide_s: f32,
    noise: bool,
    fader_db: f32,
    cutoff_hz: f32,
    resonance: f32,
    /// The `FilterMode` index into `MODE_NAMES`.
    filter_mode: usize,
    lfo_cutoff_oct: f32,
    env_oct: f32,
}

impl Default for Settings {
    /// What the default synth patch starts with.
    fn default() -> Self {
        Self::from_patch(&SynthPatch::default(), 0.0)
    }
}

impl Settings {
    /// Reads the values the keys show and change out of `patch`. The fader is
    /// not part of a patch, so it stays as it is.
    fn from_patch(patch: &SynthPatch, fader_db: f32) -> Self {
        Self {
            wave: patch.oscs[0].wave.index(),
            mono: patch.voices == 1,
            legato: patch.legato,
            glide_s: patch.glide_s,
            noise: patch.noise_level > 0.0,
            fader_db,
            cutoff_hz: patch.filter.cutoff_hz,
            resonance: patch.filter.resonance,
            filter_mode: patch.filter.mode.index(),
            lfo_cutoff_oct: patch.routing.lfo_to_cutoff_oct,
            env_oct: patch.routing.filter_env_oct,
        }
    }

    fn summary(&self) -> String {
        format!(
            "{} | {} | legato {} | glide {:.0} ms | noise {} | filter {} {:.0} Hz q {:.2} | lfo>cutoff {} oct | env {} oct | fader {:+.0} dB",
            WAVES[self.wave],
            if self.mono { "mono" } else { "poly" },
            if self.legato { "on" } else { "off" },
            self.glide_s * 1000.0,
            if self.noise { "on" } else { "off" },
            MODE_NAMES[self.filter_mode],
            self.cutoff_hz,
            self.resonance,
            self.lfo_cutoff_oct,
            self.env_oct,
            self.fader_db,
        )
    }
}

/// The presets `v` cycles through: Init (the engine's starting patch), then
/// the factory presets that have no effects: this example has no mixer to
/// play a preset's effects with, so those are left out rather than played
/// without them. Compiled once, up front.
#[derive(Debug)]
struct PresetBank {
    presets: Vec<(String, SynthPatch)>,
    current: usize,
}

impl PresetBank {
    fn new() -> Self {
        let mut presets = vec![("Init".to_string(), SynthPatch::default())];
        presets.extend(
            project::patch::presets::with_effects()
                .iter()
                .filter(|preset| preset.effects.is_empty())
                .map(|preset| (preset.patch.name.clone(), compile_patch(&preset.patch))),
        );
        Self {
            presets,
            current: 0,
        }
    }

    fn name(&self) -> &str {
        &self.presets[self.current].0
    }

    /// Moves to the next preset (wrapping) and returns its patch.
    fn advance(&mut self) -> &SynthPatch {
        self.current = (self.current + 1) % self.presets.len();
        &self.presets[self.current].1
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
    // Past both status lines (the cursor sits on the first one).
    let _ = write!(out, "\r\n\r\n");
    let _ = out.flush();
}

impl TerminalGuard {
    fn enter(kitty: bool) -> std::io::Result<Self> {
        terminal::enable_raw_mode()?;
        // From here on, an early return drops the guard and leaves raw mode.
        let mut guard = Self { kitty: false };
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
            guard.kitty = true;
        }
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore(kitty);
            previous(info);
        }));
        Ok(guard)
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

/// Keys that act again on every auto-repeat in kitty mode: the continuous
/// ones. Toggles and cycles (mono, preset, filter mode...) act once per press.
fn repeats_while_held(key: &KeyEvent) -> bool {
    key.kind == KeyEventKind::Repeat
        && matches!(
            key.code,
            KeyCode::Char('[' | ']' | ',' | '.' | '-' | '=' | '+')
        )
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
        (None, kind) if kind == KeyEventKind::Press || repeats_while_held(&key) => {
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
fn control_key(
    key: KeyEvent,
    piano: &mut Piano,
    s: &mut Settings,
    bank: &mut PresetBank,
    h: &mut EngineHandle,
) -> bool {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    if key.code == KeyCode::Char('c') && ctrl {
        return false;
    }
    // Ctrl+Z, Ctrl+V, Alt+5 and the like belong to the terminal or the window
    // manager, not to the synth.
    if key
        .modifiers
        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER)
    {
        return true;
    }
    match key.code {
        KeyCode::Esc => return false,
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
            set_synth(h, synth::VOICES, if s.mono { 1.0 } else { POLY_VOICES });
        }
        KeyCode::Char('6') => {
            s.legato = !s.legato;
            set_synth(h, synth::LEGATO, f32::from(u8::from(s.legato)));
        }
        KeyCode::Char('7') => {
            s.glide_s = next_step(s.glide_s, &GLIDES_S);
            set_synth(h, synth::GLIDE_S, s.glide_s);
        }
        KeyCode::Char('8') => {
            s.noise = !s.noise;
            set_synth(
                h,
                synth::NOISE_LEVEL,
                if s.noise { NOISE_ON_LEVEL } else { 0.0 },
            );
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
            s.lfo_cutoff_oct = next_step(s.lfo_cutoff_oct, &LFO_CUTOFF_OCTS);
            set_synth(h, synth::LFO_TO_CUTOFF_OCT, s.lfo_cutoff_oct);
        }
        KeyCode::Char('c') => {
            s.env_oct = next_step(s.env_oct, &ENV_OCTS);
            set_synth(h, synth::FILTER_ENV_OCT, s.env_oct);
        }
        KeyCode::Char('v') => {
            let patch = *bank.advance();
            *s = Settings::from_patch(&patch, s.fader_db);
            send(
                h,
                Command::SetPatch(Box::new(PatchSwap {
                    track: engine::INSTRUMENT_TRACK,
                    patch,
                })),
            );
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

/// Status prefix for the stream error flag: nothing while it is fine, else the
/// code (this example does not rebuild a lost stream; quit and start again).
fn stream_note(code: StreamErrorCode) -> String {
    match code {
        StreamErrorCode::None => String::new(),
        c if c.is_fatal() => format!("STREAM LOST: {c:?} (Esc quits) | "),
        c => format!("stream: {c:?} | "),
    }
}

/// The two status lines, each cut to the terminal width so they never wrap
/// (a wrapped line would break the redraw in place). Ends with the cursor
/// back at the start of the first line.
fn status_line(piano: &Piano, s: &Settings, bank: &PresetBank, h: &EngineHandle) -> String {
    let peak = dsp::db::gain_to_db(h.shared.take_master_peak());
    let meters = format!(
        "{}octave C{} | preset {} | peak {:>5.1} dBFS | cpu {:>4.1}% | xruns {}",
        stream_note(h.shared.stream_error()),
        i32::from(piano.base) / 12 - 1,
        bank.name(),
        peak,
        h.shared.take_cpu_load() * 100.0,
        h.shared.xruns(),
    );
    let width = terminal::size().map_or(80, |(cols, _)| usize::from(cols));
    format!(
        "\r\x1b[2K{}\r\n\x1b[2K{}\x1b[1A\r",
        fit(&meters, width),
        fit(&s.summary(), width)
    )
}

/// `line` cut to one character less than `width`, so it never reaches the
/// last column (some terminals wrap there).
fn fit(line: &str, width: usize) -> &str {
    let max = width.saturating_sub(1);
    line.char_indices()
        .nth(max)
        .map_or(line, |(i, _)| &line[..i])
}

/// The running stream or, without audio, the engine that nothing plays, and
/// the handle to it.
type Audio = (
    Option<audio_io::AudioOutput>,
    Option<engine::Engine>,
    EngineHandle,
);

fn open_audio(opts: &Options) -> Result<Audio, audio_io::AudioError> {
    if opts.no_audio {
        let (engine, handle) = engine::Engine::new(engine::EngineConfig {
            sample_rate: 48_000,
        });
        return Ok((None, Some(engine), handle));
    }
    let (output, handle) = audio_io::open(&opts.audio)?;
    println!("stream: {}", output.info());
    // `v` can load the Crash, which plays calculated buffers. They are made on
    // their own thread; a hit before they are there is quieter or silent.
    engine::crash::prepare(handle.sample_rate());
    Ok((Some(output), None, handle))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let opts = parse_args()?;
    // Keep the stream (or the unused engine) alive until the end.
    let (_output, _engine, mut handle) = open_audio(&opts)?;

    // Asks the terminal; times out after a moment where there is no answer.
    let kitty = !opts.no_kitty && supports_keyboard_enhancement().unwrap_or(false);
    let mode = if kitty {
        KeyMode::PressRelease
    } else {
        KeyMode::Gate(opts.gate)
    };
    println!(
        "keys: a w s e d f t g y h u j k o l p ; ' play | z x octave | 1-4 wave | 5 mono | 6 legato | 7 glide | 8 noise | [ ] cutoff | , . resonance | 9 filter mode | 0 lfo>cutoff | c env depth | v preset | - = + fader | space panic | Esc quit"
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
    let mut bank = PresetBank::new();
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
                        if !control_key(key, &mut piano, &mut settings, &mut bank, &mut handle) {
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
        handle.collect_garbage(); // frees replaced patches the engine retired
        if last_status.elapsed() >= Duration::from_millis(100) {
            write!(out, "{}", status_line(&piano, &settings, &bank, &handle))?;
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
    fn status_lines_are_cut_to_the_terminal_width() {
        assert_eq!(fit("abcdef", 4), "abc");
        assert_eq!(fit("abc", 80), "abc");
        assert_eq!(fit("äöäö", 3), "äö", "cuts by characters, not bytes");
        assert_eq!(fit("abc", 0), "");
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
        let mut b = PresetBank::new();
        let press = |c| key(KeyCode::Char(c), KeyModifiers::NONE, KeyEventKind::Press);
        assert!(control_key(press('1'), &mut p, &mut s, &mut b, &mut h));
        assert_eq!((s.wave, h.queued()), (0, 3), "all three oscillators");
        assert!(control_key(press('5'), &mut p, &mut s, &mut b, &mut h));
        assert!(s.mono);
        assert!(control_key(press('x'), &mut p, &mut s, &mut b, &mut h));
        assert_eq!(p.base, 72);
        assert!(control_key(press('='), &mut p, &mut s, &mut b, &mut h));
        assert_eq!(s.fader_db, 3.0);
        assert!(control_key(press('+'), &mut p, &mut s, &mut b, &mut h));
        assert_eq!(
            s.fader_db, 6.0,
            "`+` raises the fader too (its own key on Nordic layouts)"
        );
        assert!(control_key(press('-'), &mut p, &mut s, &mut b, &mut h));
        assert_eq!(s.fader_db, 3.0);
        let before = h.queued();
        for c in [']', ']', '[', ',', '.', '.', '9', '0', 'c'] {
            assert!(control_key(press(c), &mut p, &mut s, &mut b, &mut h));
        }
        assert_eq!(h.queued(), before + 9, "one command per key");
        assert!((s.cutoff_hz - 2000.0 * 0.25f32.exp2()).abs() < 0.1);
        assert!((s.resonance - 0.25).abs() < 1e-5);
        assert_eq!((s.filter_mode, s.lfo_cutoff_oct, s.env_oct), (1, 1.0, 4.0));
        for _ in 0..80 {
            control_key(press('['), &mut p, &mut s, &mut b, &mut h);
            control_key(press(','), &mut p, &mut s, &mut b, &mut h);
        }
        assert_eq!((s.cutoff_hz, s.resonance), (20.0, 0.0), "clamped");
        for _ in 0..100 {
            control_key(press(']'), &mut p, &mut s, &mut b, &mut h);
            control_key(press('.'), &mut p, &mut s, &mut b, &mut h);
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
            &mut b,
            &mut h
        ));
        assert!(!control_key(
            key(KeyCode::Esc, KeyModifiers::NONE, KeyEventKind::Press),
            &mut p,
            &mut s,
            &mut b,
            &mut h
        ));
    }

    #[test]
    fn default_settings_match_the_default_patch() {
        let s = Settings::default();
        assert_eq!(WAVES[s.wave], "saw");
        assert_eq!((s.mono, s.legato, s.noise), (false, false, false));
        assert_eq!((s.glide_s, s.fader_db), (0.0, 0.0));
        assert_eq!((s.cutoff_hz, s.resonance, s.filter_mode), (2000.0, 0.2, 0));
        assert_eq!((s.lfo_cutoff_oct, s.env_oct), (0.0, 2.0));
    }

    #[test]
    fn next_step_moves_above_the_current_value_and_wraps() {
        assert_eq!(next_step(0.0, &ENV_OCTS), 2.0);
        assert_eq!(next_step(2.0, &ENV_OCTS), 4.0);
        assert_eq!(next_step(4.0, &ENV_OCTS), 0.0);
        assert_eq!(next_step(2.5, &ENV_OCTS), 4.0, "between steps");
        assert_eq!(next_step(7.0, &ENV_OCTS), 0.0, "above all steps");
        assert_eq!(next_step(0.04, &GLIDES_S), 0.1);
    }

    /// Every preset, in the order in which `v` loads them.
    const PRESET_NAMES: [&str; 16] = [
        "Init",
        "Sub Pluck Bass",
        "Saw Lead",
        "Warm Pad",
        "Wide Lead",
        "Hollow Lead",
        "Wobble Bass",
        "Growl Bass",
        "Drift Pad",
        "Breath Pad",
        "Kick",
        "Snare",
        "Closed Hi-hat",
        "Open Hi-hat",
        "Crash",
        "Ride",
    ];

    #[test]
    fn the_preset_key_cycles_and_rederives_the_settings() {
        let (mut engine, mut h) = engine::Engine::new(engine::EngineConfig {
            sample_rate: 48_000,
        });
        let mut p = Piano::new(KeyMode::PressRelease);
        let mut s = Settings::default();
        let mut b = PresetBank::new();
        let press = |c| key(KeyCode::Char(c), KeyModifiers::NONE, KeyEventKind::Press);
        let names: Vec<&str> = b.presets.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, PRESET_NAMES);
        s.fader_db = -6.0;
        assert!(control_key(press('v'), &mut p, &mut s, &mut b, &mut h));
        assert_eq!(b.name(), "Sub Pluck Bass");
        assert!(s.mono && !s.legato && !s.noise);
        assert_eq!(s.fader_db, -6.0, "the fader is not part of a patch");
        assert_eq!(s.cutoff_hz, 400.0);
        assert_eq!(h.queued(), 1, "one SetPatch");
        assert!(control_key(press('v'), &mut p, &mut s, &mut b, &mut h));
        assert_eq!(b.name(), "Saw Lead");
        assert!(s.mono && s.legato);
        assert!((s.glide_s - 0.04).abs() < 1e-6);
        assert_eq!(s.env_oct, 1.5);
        // 1.5 is between steps: the next press goes up to 2, then 4, then 0.
        assert!(control_key(press('c'), &mut p, &mut s, &mut b, &mut h));
        assert_eq!(s.env_oct, 2.0);
        assert!(control_key(press('7'), &mut p, &mut s, &mut b, &mut h));
        assert_eq!(s.glide_s, 0.1, "0.04 s moves to the next step above");
        assert!(control_key(press('v'), &mut p, &mut s, &mut b, &mut h));
        assert_eq!(b.name(), "Warm Pad");
        assert!(!s.mono, "8 voices is poly");
        for name in &PRESET_NAMES[4..] {
            assert!(control_key(press('v'), &mut p, &mut s, &mut b, &mut h));
            assert_eq!(b.name(), *name);
        }
        assert!(control_key(press('v'), &mut p, &mut s, &mut b, &mut h));
        assert_eq!(
            (b.name(), s),
            (
                "Init",
                Settings {
                    fader_db: -6.0,
                    ..Settings::default()
                }
            )
        );
        // The engine takes every swap and hands the boxes back.
        let mut out = vec![0.0; 2 * 128];
        engine.process(&mut out);
        assert_eq!(h.collect_garbage(), 16, "one per preset change");
    }

    #[test]
    fn from_patch_reads_every_setting() {
        let mut patch = SynthPatch::default();
        patch.oscs[0].wave = dsp::osc::Waveform::Square;
        patch.voices = 1;
        patch.legato = true;
        patch.glide_s = 0.25;
        patch.noise_level = 0.3;
        patch.filter.cutoff_hz = 777.0;
        patch.filter.resonance = 0.61;
        patch.filter.mode = dsp::svf::FilterMode::BandPass;
        patch.routing.lfo_to_cutoff_oct = 1.5;
        patch.routing.filter_env_oct = -1.0;
        assert_eq!(
            Settings::from_patch(&patch, -9.0),
            Settings {
                wave: dsp::osc::Waveform::Square.index(),
                mono: true,
                legato: true,
                glide_s: 0.25,
                noise: true,
                fader_db: -9.0,
                cutoff_hz: 777.0,
                resonance: 0.61,
                filter_mode: dsp::svf::FilterMode::BandPass.index(),
                lfo_cutoff_oct: 1.5,
                env_oct: -1.0,
            }
        );
    }

    #[test]
    fn the_preset_key_swaps_the_instrument_track() {
        use engine::{Command, Engine, EngineConfig};
        let config = EngineConfig {
            sample_rate: 48_000,
        };
        let (mut engine, mut h) = Engine::new(config);
        let mut p = Piano::new(KeyMode::PressRelease);
        let mut s = Settings::default();
        let mut b = PresetBank::new();
        let press = |c| key(KeyCode::Char(c), KeyModifiers::NONE, KeyEventKind::Press);
        assert!(control_key(press('v'), &mut p, &mut s, &mut b, &mut h));
        // A reference engine that starts with the preset must sound the same,
        // which it only does if the swap reached the instrument track.
        let (mut reference, mut rh) = Engine::with_patch(config, b.presets[1].1);
        let note = || Command::NoteOn {
            track: 0,
            pitch: 60,
            vel: 100,
        };
        h.send(note()).unwrap();
        rh.send(note()).unwrap();
        let a = engine::offline::render(&mut engine, 48_000, 256);
        let r = engine::offline::render(&mut reference, 48_000, 256);
        assert!(a.iter().any(|&x| x != 0.0));
        let diff = a
            .iter()
            .zip(&r)
            .skip(a.len() / 2)
            .fold(0.0f32, |m, (x, y)| m.max((x - y).abs()));
        assert!(diff < 1e-3, "tail differs from the preset: {diff}");
    }

    #[test]
    fn modified_control_keys_do_nothing_except_ctrl_c() {
        let (_engine, mut h) = engine::Engine::new(engine::EngineConfig {
            sample_rate: 48_000,
        });
        let mut p = Piano::new(KeyMode::PressRelease);
        let mut s = Settings::default();
        let mut b = PresetBank::new();
        let base = p.base;
        for (c, m) in [
            ('z', KeyModifiers::CONTROL),
            ('v', KeyModifiers::CONTROL),
            ('5', KeyModifiers::ALT),
            ('x', KeyModifiers::SUPER),
        ] {
            let k = key(KeyCode::Char(c), m, KeyEventKind::Press);
            assert!(control_key(k, &mut p, &mut s, &mut b, &mut h), "{c}");
        }
        assert_eq!(p.base, base, "Ctrl+Z must not shift the octave");
        assert_eq!(b.name(), "Init", "Ctrl+V must not load a preset");
        assert_eq!((s.mono, h.queued()), (false, 0), "Alt+5 must not toggle");
        let ctrl_c = key(
            KeyCode::Char('c'),
            KeyModifiers::CONTROL,
            KeyEventKind::Press,
        );
        assert!(!control_key(ctrl_c, &mut p, &mut s, &mut b, &mut h));
    }

    #[test]
    fn only_continuous_control_keys_repeat() {
        let now = Instant::now();
        let mut p = Piano::new(KeyMode::PressRelease);
        let rep = |c| key(KeyCode::Char(c), KeyModifiers::NONE, KeyEventKind::Repeat);
        for c in ['[', ']', ',', '.', '-', '=', '+'] {
            assert_eq!(route_key(&mut p, rep(c), now), KeyOutcome::Control(rep(c)));
        }
        for c in ['5', '6', '8', '9', 'v', 'c', '7', '0', 'z', ' '] {
            assert_eq!(route_key(&mut p, rep(c), now), KeyOutcome::Nothing, "{c}");
        }
    }

    #[test]
    fn the_status_line_shows_a_lost_stream() {
        let (_engine, h) = engine::Engine::new(engine::EngineConfig {
            sample_rate: 48_000,
        });
        let (p, s, b) = (
            Piano::new(KeyMode::PressRelease),
            Settings::default(),
            PresetBank::new(),
        );
        assert!(!status_line(&p, &s, &b, &h).contains("stream"));
        h.shared
            .set_stream_error(StreamErrorCode::DeviceNotAvailable);
        let line = status_line(&p, &s, &b, &h);
        assert!(line.contains("STREAM LOST: DeviceNotAvailable"), "{line}");
        assert_eq!(
            stream_note(StreamErrorCode::DeviceChanged),
            "stream: DeviceChanged | "
        );
        assert_eq!(stream_note(StreamErrorCode::None), "");
    }
}
