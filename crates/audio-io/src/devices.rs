//! Host and device selection and enumeration.

use cpal::traits::{DeviceTrait, HostTrait};
use cpal::{Device, DeviceId, Host, HostId, SupportedBufferSize, SupportedStreamConfig};

use crate::{AudioError, OutputOptions};

/// Names of the hosts compiled in and usable on this machine.
#[must_use]
pub fn available_hosts() -> Vec<String> {
    cpal::available_hosts()
        .iter()
        .map(|id| id.name().to_owned())
        .collect()
}

fn parse_host(name: &str) -> Result<HostId, AudioError> {
    name.parse().map_err(|_| {
        AudioError::new(
            "select host",
            format!(
                "unknown host {name:?} (available: {})",
                available_hosts().join(", ")
            ),
        )
    })
}

/// Which host to open: the named one, else the one the device id belongs to,
/// else `None` (the default host). A named host that differs from the id's
/// host is an error, because the device cannot be found there.
fn host_choice(name: Option<&str>, id: Option<&DeviceId>) -> Result<Option<HostId>, AudioError> {
    let named = name.map(parse_host).transpose()?;
    match (named, id) {
        (Some(host), Some(id)) if id.host() != host => Err(AudioError::new(
            "select device",
            format!(
                "device {id} belongs to host {}, not {} (drop --host or pick a matching one)",
                id.host().name(),
                host.name()
            ),
        )),
        (Some(host), _) => Ok(Some(host)),
        (None, id) => Ok(id.map(DeviceId::host)),
    }
}

pub(crate) fn parse_device_id(id: &str) -> Result<DeviceId, AudioError> {
    id.parse()
        .map_err(|e| AudioError::from_cpal("parse device id", &e))
}

fn open_host(id: Option<HostId>) -> Result<Host, AudioError> {
    match id {
        None => Ok(cpal::default_host()),
        Some(id) => cpal::host_from_id(id).map_err(|e| AudioError::from_cpal("open host", &e)),
    }
}

fn select_host(name: Option<&str>) -> Result<Host, AudioError> {
    open_host(host_choice(name, None)?)
}

/// Opens the host and device the options name. Without `--host`, the host of
/// a `--device` id is used, so ids printed by `--list-devices` always work.
pub(crate) fn select_output(opts: &OutputOptions) -> Result<(Host, Device), AudioError> {
    let id = opts.device.as_deref().map(parse_device_id).transpose()?;
    let host = open_host(host_choice(opts.host.as_deref(), id.as_ref())?)?;
    let device = match id {
        None => host
            .default_output_device()
            .ok_or_else(|| AudioError::new("open device", "no default output device"))?,
        Some(id) => host
            .device_by_id(&id)
            .ok_or_else(|| AudioError::new("open device", format!("no device with id {id}")))?,
    };
    Ok((host, device))
}

pub(crate) fn device_label(device: &Device) -> String {
    match (device.id(), device.description()) {
        (Ok(id), Ok(desc)) => format!("{desc} ({id})"),
        (Ok(id), Err(_)) => id.to_string(),
        (Err(_), Ok(desc)) => desc.to_string(),
        (Err(_), Err(_)) => "unknown device".to_owned(),
    }
}

/// One output device as listed by [`enumerate`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceEntry {
    pub host: String,
    /// Pass this to `--device`.
    pub id: String,
    pub name: String,
    pub is_default: bool,
    pub sample_rate: Option<u32>,
    /// Supported fixed buffer sizes in frames, when the device reports them.
    pub buffer_range: Option<(u32, u32)>,
}

pub(crate) fn buffer_range(config: &SupportedStreamConfig) -> Option<(u32, u32)> {
    match config.buffer_size() {
        SupportedBufferSize::Range { min, max } => Some((*min, *max)),
        SupportedBufferSize::Unknown => None,
    }
}

/// What a device reports about itself; every part may be missing.
struct DeviceParts {
    id: Option<DeviceId>,
    name: Option<String>,
    sample_rate: Option<u32>,
    buffer_range: Option<(u32, u32)>,
}

fn device_parts(device: &Device) -> DeviceParts {
    let config = device.default_output_config().ok();
    DeviceParts {
        id: device.id().ok(),
        name: device.description().ok().map(|d| d.to_string()),
        sample_rate: config.as_ref().map(SupportedStreamConfig::sample_rate),
        buffer_range: config.as_ref().and_then(buffer_range),
    }
}

fn make_entry(host_name: &str, parts: DeviceParts, default_id: Option<&DeviceId>) -> DeviceEntry {
    DeviceEntry {
        host: host_name.to_owned(),
        id: parts
            .id
            .as_ref()
            .map_or_else(|| "?".to_owned(), ToString::to_string),
        name: parts.name.unwrap_or_default(),
        is_default: parts.id.is_some() && parts.id.as_ref() == default_id,
        sample_rate: parts.sample_rate,
        buffer_range: parts.buffer_range,
    }
}

fn host_entries(host_id: HostId, host: &Host) -> Result<Vec<DeviceEntry>, AudioError> {
    let default_id = host.default_output_device().and_then(|d| d.id().ok());
    let devices = host
        .output_devices()
        .map_err(|e| AudioError::from_cpal("list devices", &e))?;
    Ok(devices
        .map(|d| make_entry(host_id.name(), device_parts(&d), default_id.as_ref()))
        .collect())
}

/// Lists the output devices of one host, or of every usable host when `host`
/// is `None` (hosts that fail to open or list are skipped then).
pub fn enumerate(host: Option<&str>) -> Result<Vec<DeviceEntry>, AudioError> {
    if let Some(name) = host {
        let chosen = select_host(Some(name))?;
        return host_entries(chosen.id(), &chosen);
    }
    let mut entries = Vec::new();
    for host_id in cpal::available_hosts() {
        let Ok(opened) = cpal::host_from_id(host_id) else {
            continue;
        };
        entries.extend(host_entries(host_id, &opened).unwrap_or_default());
    }
    Ok(entries)
}

/// Lists hosts and their output devices as `host: id — description` lines.
pub fn list_devices() -> Vec<String> {
    let entries = enumerate(None).unwrap_or_default();
    entries
        .iter()
        .map(|e| {
            let mark = if e.is_default { " (default)" } else { "" };
            format!("{}: {} — {}{mark}", e.host, e.id, e.name)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_host_lists_available_hosts() {
        let Err(err) = select_host(Some("no-such-host")) else {
            panic!("expected an error")
        };
        assert_eq!(err.context, "select host");
        let all = available_hosts();
        assert!(!all.is_empty(), "cpal always compiles in one host");
        assert!(all.iter().all(|h| err.message.contains(h.as_str())));
        assert!(err.message.contains("no-such-host"));
    }

    fn id_of(host: HostId, name: &str) -> DeviceId {
        DeviceId::new(host, name)
    }

    #[test]
    fn host_follows_the_device_id() {
        let hosts = cpal::available_hosts();
        let id = id_of(hosts[0], "x");
        assert_eq!(host_choice(None, Some(&id)).unwrap(), Some(hosts[0]));
        assert_eq!(host_choice(None, None).unwrap(), None);
        assert_eq!(
            host_choice(Some(hosts[0].name()), Some(&id)).unwrap(),
            Some(hosts[0])
        );
        assert_eq!(
            host_choice(Some(hosts[0].name()), None).unwrap(),
            Some(hosts[0])
        );
    }

    #[test]
    fn host_and_device_id_must_agree() {
        let hosts = cpal::available_hosts();
        if hosts.len() < 2 {
            eprintln!("SKIPPED host_and_device_id_must_agree: only one host compiled in");
            return;
        }
        let id = id_of(hosts[0], "x");
        let err = host_choice(Some(hosts[1].name()), Some(&id)).unwrap_err();
        assert_eq!(err.context, "select device");
        assert!(err.message.contains(hosts[0].name()), "{}", err.message);
        assert!(err.message.contains(hosts[1].name()), "{}", err.message);
    }

    #[test]
    fn device_id_of_another_host_parses_without_host_option() {
        // An id printed by --list-devices for a non-default host must resolve.
        for host in cpal::available_hosts() {
            let text = format!("{}:some-device", host.name());
            let id = parse_device_id(&text).unwrap();
            assert_eq!(host_choice(None, Some(&id)).unwrap(), Some(host), "{text}");
        }
    }

    fn parts(id: Option<DeviceId>, name: Option<&str>) -> DeviceParts {
        DeviceParts {
            id,
            name: name.map(str::to_owned),
            sample_rate: Some(48_000),
            buffer_range: Some((32, 4096)),
        }
    }

    #[test]
    fn entry_marks_only_the_default_device() {
        let host = cpal::available_hosts()[0];
        let (a, b) = (id_of(host, "a"), id_of(host, "b"));
        let entry = make_entry("h", parts(Some(a.clone()), Some("A")), Some(&a));
        assert!(entry.is_default);
        assert_eq!(entry.id, a.to_string());
        assert_eq!(entry.name, "A");
        assert_eq!(entry.host, "h");
        assert_eq!(entry.sample_rate, Some(48_000));
        assert_eq!(entry.buffer_range, Some((32, 4096)));
        assert!(!make_entry("h", parts(Some(a.clone()), None), Some(&b)).is_default);
        assert!(!make_entry("h", parts(Some(a), None), None).is_default);
    }

    #[test]
    fn entry_without_id_or_name_uses_placeholders() {
        let entry = make_entry("h", parts(None, None), None);
        assert_eq!(entry.id, "?");
        assert_eq!(entry.name, "");
        assert!(!entry.is_default, "no id never counts as the default");
    }

    #[test]
    fn enumerate_lists_only_known_hosts() {
        let entries = enumerate(None).expect("enumerating all hosts never fails");
        let hosts = available_hosts();
        for e in &entries {
            assert!(hosts.contains(&e.host), "{e:?}");
            assert!(!e.id.is_empty(), "{e:?}");
        }
        if entries.is_empty() {
            eprintln!("enumerate_lists_only_known_hosts: no devices on this machine");
        }
    }

    #[test]
    fn enumerating_one_host_is_ok_or_a_typed_error() {
        for host in available_hosts() {
            match enumerate(Some(&host)) {
                Ok(entries) => assert!(entries.iter().all(|e| e.host == host)),
                Err(err) => assert!(
                    ["open host", "list devices"].contains(&err.context),
                    "{err}"
                ),
            }
        }
    }

    #[test]
    fn select_unknown_device_names_the_id() {
        let opts = |device: &str| OutputOptions {
            device: Some(device.to_owned()),
            ..OutputOptions::default()
        };
        let Some(host) = cpal::available_hosts()
            .into_iter()
            .find(|id| cpal::host_from_id(*id).is_ok())
        else {
            eprintln!("SKIPPED select_unknown_device_names_the_id: no usable host");
            return;
        };
        let id = format!("{host}:no-such-device");
        let Err(err) = select_output(&opts(&id)) else {
            panic!("expected an error")
        };
        assert!(
            err.message.contains(&format!("no device with id {id}")),
            "{err}"
        );
        let Err(err) = select_output(&opts("not-an-id")) else {
            panic!("expected an error")
        };
        assert_eq!(err.context, "parse device id");
    }

    #[test]
    fn enumerate_unknown_host_is_error() {
        let err = enumerate(Some("no-such-host")).unwrap_err();
        assert_eq!(err.context, "select host");
    }
}
