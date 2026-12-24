//! MIDI input devices: one thread that connects every input port as it appears
//! and closes those that are gone. Connecting and closing can take long, so
//! none of it happens on the caller's thread.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use midir::{Ignore, InitError, MidiInput, MidiInputConnection};

/// Our ALSA client name. Ports of it are never connected.
const CLIENT: &str = "synth-midi";
/// How often the ports are listed: there is no hotplug notification.
const POLL: Duration = Duration::from_secs(1);
/// The wait before trying again without MIDI support.
const RETRY: Duration = Duration::from_secs(10);
/// The message releasing every note.
const ALL_NOTES_OFF: [u8; 3] = [0xB0, 123, 0];

/// Takes one MIDI message with its status byte, on a device's thread.
pub type Sink = Arc<dyn Fn(&[u8]) + Send + Sync>;

/// What the manager last saw.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Status {
    /// Names of the connected devices.
    pub devices: Vec<String>,
    /// Why devices cannot be listed or opened.
    pub error: Option<String>,
}

/// The running manager thread. It is never joined: the process's exit closes
/// the ports.
#[derive(Debug)]
pub struct Manager {
    status: Arc<Mutex<Status>>,
}

impl Manager {
    /// Starts the thread; every connected device's messages go to `sink`.
    #[must_use]
    pub fn start(sink: Sink) -> Self {
        let status = Arc::new(Mutex::new(Status::default()));
        let shared = Arc::clone(&status);
        let spawned = thread::Builder::new()
            .name("midi-devices".to_owned())
            .spawn(move || run(&sink, &shared));
        if let Err(e) = spawned {
            lock(&status).error = Some(e.to_string());
        }
        Self { status }
    }

    #[must_use]
    pub fn status(&self) -> Status {
        lock(&self.status).clone()
    }
}

fn lock(status: &Mutex<Status>) -> MutexGuard<'_, Status> {
    status.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A port as listed: its id and the name it is shown by.
type Port = (String, String);

/// An open connection; dropping it closes the port.
struct Device<C = MidiInputConnection<()>> {
    port: Port,
    _connection: C,
}

/// A client used only to list the ports.
fn open_scanner() -> Result<MidiInput, InitError> {
    // Without a sequencer the ALSA library writes its complaint to stderr,
    // over the terminal UI, so it is not asked at all.
    #[cfg(target_os = "linux")]
    if std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/snd/seq")
        .is_err()
    {
        return Err(InitError);
    }
    MidiInput::new(CLIENT)
}

fn run(sink: &Sink, status: &Mutex<Status>) {
    let scanner = wait_for_scanner(status);
    let mut open: Vec<Device> = Vec::new();
    loop {
        let listed = list(&scanner);
        // Closed before the status says so: no message follows.
        close_gone(&mut open, &listed, sink);
        let error = connect_new(listed, &mut open, sink);
        let devices = open.iter().map(|d| d.port.1.clone()).collect();
        *lock(status) = Status { devices, error };
        thread::sleep(POLL);
    }
}

fn wait_for_scanner(status: &Mutex<Status>) -> MidiInput {
    loop {
        match open_scanner() {
            Ok(scanner) => return scanner,
            Err(e) => lock(status).error = Some(e.to_string()),
        }
        thread::sleep(RETRY);
    }
}

/// Closes the open ports that are no longer listed. A closed port sends no more
/// note-offs, and another of the same name may take its place unnoticed, so
/// `sink` is then told to release every note.
fn close_gone<C>(open: &mut Vec<Device<C>>, listed: &[Port], sink: &Sink) {
    let before = open.len();
    open.retain(|d| listed.contains(&d.port));
    if open.len() < before {
        sink(&ALL_NOTES_OFF);
    }
}

/// Connects the listed ports that are not open yet. Returns the last failure.
fn connect_new(listed: Vec<Port>, open: &mut Vec<Device>, sink: &Sink) -> Option<String> {
    let mut error = None;
    for port in listed {
        if open.iter().any(|d| d.port == port) {
            continue;
        }
        match connect(&port, sink) {
            Ok(device) => open.push(device),
            Err(e) => error = Some(format!("{}: {e}", port.1)),
        }
    }
    error
}

fn list(scanner: &MidiInput) -> Vec<Port> {
    scanner
        .ports()
        .iter()
        .filter_map(|p| {
            let name = shown_name(&scanner.port_name(p).ok()?)?;
            Some((p.id(), name))
        })
        .collect()
}

/// Connects `port` with a client of its own.
fn connect(port: &Port, sink: &Sink) -> Result<Device, String> {
    let mut input = MidiInput::new(CLIENT).map_err(|e| e.to_string())?;
    // Sysex, clock and active sensing are of no use here.
    input.ignore(Ignore::All);
    let target = input
        .find_port_by_id(&port.0)
        .ok_or_else(|| "gone".to_owned())?;
    let sink = Arc::clone(sink);
    let connection = input
        .connect(&target, "input", move |_, message, ()| sink(message), ())
        .map_err(|e| e.to_string())?;
    Ok(Device {
        port: port.clone(),
        _connection: connection,
    })
}

/// The name shown for a port named `client:port N:M` (without the numbers),
/// or `None` for one that is not a keyboard: the kernel's loopback, PipeWire's
/// bridges and ourselves.
fn shown_name(name: &str) -> Option<String> {
    let skipped = ["Midi Through", "PipeWire"];
    let ours = name
        .strip_prefix(CLIENT)
        .is_some_and(|rest| rest.starts_with(':'));
    if ours || skipped.iter().any(|s| name.starts_with(s)) {
        return None;
    }
    let number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let stripped = name.rsplit_once(' ').and_then(|(head, tail)| {
        let (client, port) = tail.split_once(':')?;
        (number(client) && number(port)).then_some(head)
    });
    Some(stripped.unwrap_or(name).to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn port_numbers_are_not_part_of_the_name() {
        for (raw, shown) in [
            (
                "Keystation:Keystation MIDI 1 24:0",
                "Keystation:Keystation MIDI 1",
            ),
            ("A:B 128:12", "A:B"),
            ("A:B 2", "A:B 2"),
            ("A:B x:1", "A:B x:1"),
            ("A:B", "A:B"),
            ("synth-midival:out 130:0", "synth-midival:out"),
        ] {
            assert_eq!(shown_name(raw).as_deref(), Some(shown), "{raw}");
        }
    }

    #[test]
    fn loopback_pipewire_and_own_ports_are_skipped() {
        for raw in [
            "Midi Through:Midi Through Port-0 14:0",
            "PipeWire-System:input 129:0",
            "PipeWire-RT-Event:input 130:0",
            "synth-midi:input 131:0",
        ] {
            assert_eq!(shown_name(raw), None, "{raw}");
        }
    }

    fn port(id: &str) -> Port {
        (id.to_owned(), "Keys".to_owned())
    }

    /// What the sink heard while closing the gone ones of `open`.
    fn heard_on_close(open: &[&str], listed: &[&str]) -> Vec<Vec<u8>> {
        let heard = Arc::new(Mutex::new(Vec::new()));
        let shared = Arc::clone(&heard);
        let sink: Sink = Arc::new(move |m: &[u8]| shared.lock().unwrap().push(m.to_vec()));
        let mut open: Vec<Device<()>> = open
            .iter()
            .map(|id| Device {
                port: port(id),
                _connection: (),
            })
            .collect();
        let listed: Vec<Port> = listed.iter().map(|id| port(id)).collect();
        close_gone(&mut open, &listed, &sink);
        assert!(open.iter().all(|d| listed.contains(&d.port)));
        heard.lock().unwrap().clone()
    }

    #[test]
    fn closing_a_port_releases_every_note() {
        // The second port has the same name, so the names alone do not change.
        assert_eq!(heard_on_close(&["24:0"], &["28:0"]), [[0xB0, 123, 0]]);
        assert_eq!(heard_on_close(&["24:0", "28:0"], &[]), [[0xB0, 123, 0]]);
    }

    #[test]
    fn ports_that_stay_release_nothing() {
        assert!(heard_on_close(&["24:0"], &["24:0", "28:0"]).is_empty());
        assert!(heard_on_close(&[], &["24:0"]).is_empty());
    }
}
