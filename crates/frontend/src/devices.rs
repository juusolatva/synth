//! `--list-devices` output.

use audio_io::DeviceEntry;

use crate::plain::plain;

fn rate_text(entry: &DeviceEntry) -> String {
    entry
        .sample_rate
        .map_or_else(|| "? Hz".to_owned(), |r| format!("{r} Hz"))
}

fn buffer_text(entry: &DeviceEntry) -> String {
    entry.buffer_range.map_or_else(
        || "buffer ?".to_owned(),
        |(min, max)| format!("buffer {min}..{max}"),
    )
}

/// One row: `id | name | default? | rate | buffer range`, so the id column can
/// be pasted into `--device`.
fn device_row(entry: &DeviceEntry) -> String {
    let default = if entry.is_default { "default" } else { "-" };
    format!(
        "  {} | {} | {default} | {} | {}",
        entry.id,
        entry.name,
        rate_text(entry),
        buffer_text(entry)
    )
}

/// The hosts, each followed by its output devices. A machine with no device
/// at all prints "no devices".
pub fn list_lines(hosts: &[String], entries: &[DeviceEntry]) -> Vec<String> {
    if entries.is_empty() {
        return vec!["no devices".to_owned()];
    }
    let mut lines = Vec::new();
    for host in hosts {
        lines.push(format!("host: {host}"));
        let mut mine = entries.iter().filter(|e| &e.host == host).peekable();
        if mine.peek().is_none() {
            lines.push("  (no output devices)".to_owned());
        }
        lines.extend(mine.map(device_row));
    }
    lines
}

/// Prints the listing to stdout.
pub fn print_devices() {
    let entries = audio_io::enumerate(None).unwrap_or_default();
    for line in list_lines(&audio_io::available_hosts(), &entries) {
        println!("{}", plain(&line));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(host: &str, id: &str, is_default: bool) -> DeviceEntry {
        DeviceEntry {
            host: host.into(),
            id: id.into(),
            name: "Speakers".into(),
            is_default,
            sample_rate: Some(48_000),
            buffer_range: Some((32, 4096)),
        }
    }

    #[test]
    fn no_devices_is_a_plain_message() {
        let hosts = ["alsa".to_owned()];
        assert_eq!(list_lines(&hosts, &[]), ["no devices"]);
    }

    #[test]
    fn rows_group_by_host_and_start_with_the_id() {
        let hosts = ["pipewire".to_owned(), "jack".to_owned()];
        let lines = list_lines(&hosts, &[entry("pipewire", "pipewire:7", true)]);
        assert_eq!(
            lines,
            [
                "host: pipewire",
                "  pipewire:7 | Speakers | default | 48000 Hz | buffer 32..4096",
                "host: jack",
                "  (no output devices)",
            ]
        );
    }

    #[test]
    fn unknown_rate_and_range_print_question_marks() {
        let mut e = entry("alsa", "alsa:x", false);
        e.sample_rate = None;
        e.buffer_range = None;
        assert_eq!(device_row(&e), "  alsa:x | Speakers | - | ? Hz | buffer ?");
    }
}
