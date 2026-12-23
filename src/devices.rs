//! Audio endpoints, read straight from the MMDevices registry (fast, no COM,
//! and it includes unplugged endpoints so per-device settings survive replugs).
//! Outputs and microphones are the same kind of entry in two registry branches.

use crate::model::{Mode, State, Target};
#[cfg(windows)]
use winreg::RegKey;
#[cfg(windows)]
use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ};

#[cfg(windows)]
const AUDIO: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio";
#[cfg(windows)]
const P_NAME: &str = "{a45c254e-df1c-4efd-8020-67d146a850e0},2";
#[cfg(windows)]
const P_IFACE: &str = "{b3f8fa53-0004-438e-9003-51a46e139bfc},6";
#[cfg(windows)]
const P_FORM: &str = "{1da5d803-d492-4edd-8c23-e0c0ffee7f0e},0";

/// Registry path of an endpoint branch: outputs (`Render`) or inputs (`Capture`).
#[cfg(windows)]
pub fn branch(capture: bool) -> String {
    format!(r"{AUDIO}\{}", if capture { "Capture" } else { "Render" })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    Speakers,
    Headphones,
    Headset,
    Digital,
    Display,
    Microphone,
    Line,
    Other,
}

impl Form {
    #[cfg(windows)]
    fn from_reg(v: u32) -> Form {
        match v {
            1 => Form::Speakers,
            2 => Form::Line,
            3 => Form::Headphones,
            4 => Form::Microphone,
            5 | 6 => Form::Headset,
            7 | 8 => Form::Digital,
            9 => Form::Display,
            _ => Form::Other,
        }
    }

    pub fn glyph(self) -> &'static str {
        match self {
            Form::Headphones | Form::Headset => "🎧",
            Form::Speakers => "🔊",
            Form::Display => "🖵",
            Form::Microphone => "🎤",
            _ => "♪",
        }
    }

    /// Worth looking up a headphone measurement for.
    pub fn is_headphone(self) -> bool {
        matches!(self, Form::Headphones | Form::Headset)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioDevice {
    /// Endpoint GUID, lowercase with braces.
    pub id: String,
    /// "Headphones", "Speakers", "Microphone"...
    pub name: String,
    /// Adapter or product: "Realtek(R) Audio", "WH-1000XM4", "HyperX SoloCast".
    pub interface: String,
    pub active: bool,
    pub form: Form,
    /// Equalizer APO is installed on this endpoint.
    pub apo: bool,
    pub default: bool,
    /// An input (microphone, line in) rather than an output.
    pub capture: bool,
}

impl AudioDevice {
    pub fn label(&self) -> String {
        if self.interface.is_empty() {
            self.name.clone()
        } else {
            format!("{} ({})", self.name, self.interface)
        }
    }

    /// Short label for chips: the product name when it's more telling than "Headphones".
    pub fn short(&self) -> String {
        let generic = [
            "headphones",
            "speakers",
            "headset",
            "headset earphone",
            "headset microphone",
            "microphone",
            "microphone array",
            "line in",
            "digital output",
            "realtek digital output",
        ];
        if !self.interface.is_empty() && generic.contains(&self.name.to_lowercase().as_str()) {
            let iface = self.interface.replace("(R)", "").replace("High Definition Audio", "HD Audio");
            format!("{} · {}", self.name, iface.trim())
        } else {
            self.name.clone()
        }
    }
}

/// Use the default render endpoint, never the first device or a microphone.
pub fn current_output(devices: &[AudioDevice]) -> Option<&AudioDevice> {
    devices.iter().find(|d| d.default && d.active && !d.capture)
}

pub fn current_input(devices: &[AudioDevice]) -> Option<&AudioDevice> {
    devices.iter().find(|d| d.default && d.active && d.capture)
}

pub fn output_target(mode: Mode, devices: &[AudioDevice]) -> Target {
    match (mode, current_output(devices)) {
        (Mode::PerDevice | Mode::Auto, Some(d)) => Target::Device(d.id.clone()),
        _ => Target::Global,
    }
}

/// A manual per-device selection is stronger evidence than a model name.
/// Match a complete, distinctive model suffix, e.g. ATH-M50xSTS-WL, never
/// a generic "Speakers", a partial number, or two competing setups.
pub fn suggested_setup(st: &State, d: &AudioDevice) -> Option<u64> {
    let manual = if d.capture {
        st.mic(&d.id)
    } else {
        st.device(&d.id).filter(|dev| !dev.follow_global)
    };
    if let Some(id) = manual.and_then(|dev| dev.active_setup)
        && st.setup(id).is_some_and(|s| s.mic == d.capture)
    {
        return Some(id);
    }
    if d.capture && manual.is_some_and(|m| m.chain != crate::model::Chain::FLAT) {
        return None;
    }
    let normalize = |s: &str| {
        s.to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    };
    let names = [normalize(&d.interface), normalize(&d.name)];
    let mut candidates = st.setups.iter().filter(|s| s.mic == d.capture).filter(|s| {
        let setup = normalize(&s.name);
        names.iter().any(|name| {
            let distinctive = name.chars().filter(|c| c.is_alphanumeric()).count() >= 5
                && name.chars().any(|c| c.is_ascii_digit())
                && name.chars().any(|c| c.is_alphabetic());
            distinctive && (setup == *name || setup.strip_suffix(name.as_str()).is_some_and(|prefix| prefix.ends_with(' ')))
        })
    });
    let first = candidates.next()?;
    candidates.next().is_none().then_some(first.id)
}

/// Learn a link once. Subsequent switches only select a target, without
/// reapplying snapshots or changing the user's manual modes.
pub fn link_new_outputs(st: &mut State, devices: &[AudioDevice]) -> bool {
    if st.mode != Mode::Auto {
        return false;
    }
    let mut changed = false;
    for d in devices.iter().filter(|d| !d.capture) {
        if st.auto_output(&d.id).is_none()
            && let Some(sid) = suggested_setup(st, d)
        {
            changed |= st.assign_output(&d.id, &d.label(), Some(sid));
        }
    }
    changed
}

pub fn link_new_inputs(st: &mut State, devices: &[AudioDevice]) -> bool {
    if !st.input_auto {
        return false;
    }
    let mut changed = false;
    for d in devices.iter().filter(|d| d.capture && d.active) {
        if st.auto_input(&d.id).is_none()
            && let Some(sid) = suggested_setup(st, d)
        {
            changed |= st.assign(&Target::Mic(d.id.clone()), &d.label(), Some(sid));
        }
    }
    changed
}

/// Active and unplugged outputs (disabled and removed ones are skipped),
/// default first, then active, then by name.
pub fn list() -> Vec<AudioDevice> {
    read(false)
}

/// Active and unplugged inputs, in the same order as [`list`].
pub fn list_capture() -> Vec<AudioDevice> {
    read(true)
}

#[cfg(windows)]
fn read(capture: bool) -> Vec<AudioDevice> {
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let Ok(root) = hklm.open_subkey_with_flags(branch(capture), KEY_READ) else {
        return Vec::new();
    };
    let apo = crate::apo::installed_endpoints();
    let default = if capture {
        crate::sys::default_input()
    } else {
        crate::sys::default_output()
    };
    let mut out = Vec::new();
    for guid in root.enum_keys().flatten() {
        let Ok(key) = root.open_subkey_with_flags(&guid, KEY_READ) else {
            continue;
        };
        let state: u32 = key.get_value("DeviceState").unwrap_or(0);
        // Devices turned off in Sound settings keep their plugged state and gain this flag.
        if state & 0x1000_0000 != 0 {
            continue;
        }
        let active = match state & 0xF {
            1 => true,
            8 => false,
            _ => continue,
        };
        let Ok(props) = key.open_subkey_with_flags("Properties", KEY_READ) else {
            continue;
        };
        let name: String = props.get_value(P_NAME).unwrap_or_default();
        if name.is_empty() {
            continue;
        }
        let id = guid.to_ascii_lowercase();
        out.push(AudioDevice {
            interface: props.get_value(P_IFACE).unwrap_or_default(),
            form: Form::from_reg(props.get_value(P_FORM).unwrap_or(10)),
            apo: apo.contains(&id) || fx_has_apo(&key),
            default: default.as_deref() == Some(id.as_str()),
            active,
            name,
            id,
            capture,
        });
    }
    out.sort_by(|a, b| {
        b.default
            .cmp(&a.default)
            .then(b.active.cmp(&a.active))
            .then(a.label().cmp(&b.label()))
    });
    out
}

/// The endpoint's effect chain references Equalizer APO's pre- or post-mix class.
#[cfg(windows)]
fn fx_has_apo(endpoint: &RegKey) -> bool {
    const CLSIDS: [&str; 2] = ["{eacd2258-fcac-4ff4-b36d-419e924a6d79}", "{ec1cc9ce-faed-4822-828a-82a81a6f018f}"];
    let Ok(fx) = endpoint.open_subkey_with_flags("FxProperties", KEY_READ) else {
        return false;
    };
    fx.enum_values().flatten().any(|(_, v)| {
        let s = v.to_string().to_ascii_lowercase();
        CLSIDS.iter().any(|c| s.contains(c))
    })
}

/// Linux: the PipeWire/PulseAudio sinks (outputs) or sources (inputs, minus monitors),
/// from `pactl`. `apo` means "Easy Effects processes this", which is true for all.
#[cfg(not(windows))]
fn read(capture: bool) -> Vec<AudioDevice> {
    let kind = if capture { "sources" } else { "sinks" };
    let default = if capture { crate::sys::default_input() } else { crate::sys::default_output() };
    let mut cmd = std::process::Command::new("pactl");
    let Some(out) = crate::proc::output(cmd.args(["-f", "json", "list", kind]), crate::proc::QUICK) else {
        return Vec::new();
    };
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(&out) else {
        return Vec::new();
    };
    let mut devices: Vec<AudioDevice> = v
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|d| {
            let id = d["name"].as_str()?.to_string();
            if capture && id.ends_with(".monitor") {
                return None;
            }
            let name = d["description"].as_str().unwrap_or(&id).to_string();
            let port = d["active_port"].as_str().unwrap_or("").to_ascii_lowercase();
            let form = if capture {
                Form::Microphone
            } else if port.contains("headphone") {
                Form::Headphones
            } else if port.contains("headset") {
                Form::Headset
            } else if port.contains("hdmi") || port.contains("iec958") {
                Form::Digital
            } else if port.contains("speaker") {
                Form::Speakers
            } else {
                Form::Other
            };
            Some(AudioDevice {
                default: default.as_deref() == Some(id.as_str()),
                id,
                name,
                interface: String::new(),
                active: true,
                form,
                apo: true,
                capture,
            })
        })
        .collect();
    devices.sort_by(|a, b| b.default.cmp(&a.default).then(a.label().cmp(&b.label())));
    devices
}

/// Resolve user input to a device: "default", a GUID fragment or part of the name.
pub fn find<'a>(devices: &'a [AudioDevice], query: &str) -> Option<&'a AudioDevice> {
    let q = query.trim().to_lowercase();
    if q == "default" {
        return devices.iter().find(|d| d.default);
    }
    if let Some(d) = devices
        .iter()
        .find(|d| d.id.trim_matches(['{', '}']).starts_with(q.trim_matches(['{', '}'])) && q.len() >= 4)
    {
        return Some(d);
    }
    let hits: Vec<_> = devices.iter().filter(|d| d.label().to_lowercase().contains(&q)).collect();
    // Prefer active endpoints when the same name exists unplugged too.
    hits.iter().find(|d| d.active).or(hits.first()).copied()
}
