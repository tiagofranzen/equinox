//! Easy Effects backend (Linux). State -> an Easy Effects output preset
//! (`equinox.json`), loaded with `easyeffects -l equinox`. Works with the
//! Flatpak and the native package; the Flatpak is preferred when installed.

use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::{Map, Value, json};

use crate::engine::{self, Resolved};
use crate::model::{Band, FilterKind, State};

/// Shown in Easy Effects before the name of what is applied.
pub const BASE_NAME: &str = "Equinox";
/// Presets written before the name carried the EQ were called this.
const LEGACY_NAME: &str = "equinox";
const FLATPAK_ID: &str = "com.github.wwmm.easyeffects";
/// The equalizer plugin has at most this many bands.
pub const MAX_BANDS: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flavor {
    Flatpak,
    Native,
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(std::env::temp_dir)
}

/// Where Easy Effects keeps its data, per install type.
fn data_dir(flavor: Flavor) -> PathBuf {
    match flavor {
        Flavor::Flatpak => home().join(".var/app").join(FLATPAK_ID).join("data/easyeffects"),
        Flavor::Native => std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home().join(".local/share"))
            .join("easyeffects"),
    }
}

fn has_flatpak() -> bool {
    Command::new("flatpak")
        .args(["info", FLATPAK_ID])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn has_native() -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join("easyeffects").is_file()))
}

/// Which Easy Effects to drive. `EQUINOX_EASYEFFECTS=flatpak|native` overrides.
pub fn flavor() -> Option<Flavor> {
    match std::env::var("EQUINOX_EASYEFFECTS").ok().as_deref() {
        Some("flatpak") => return Some(Flavor::Flatpak),
        Some("native") => return Some(Flavor::Native),
        _ => {}
    }
    if has_flatpak() {
        Some(Flavor::Flatpak)
    } else if has_native() {
        Some(Flavor::Native)
    } else {
        None
    }
}

/// Folder Easy Effects reads output presets from.
pub fn preset_dir(flavor: Flavor) -> PathBuf {
    data_dir(flavor).join("output")
}

fn command(flavor: Flavor) -> Command {
    match flavor {
        Flavor::Flatpak => {
            let mut c = Command::new("flatpak");
            c.args(["run", FLATPAK_ID]);
            c
        }
        Flavor::Native => Command::new("easyeffects"),
    }
}

/// Ask a running Easy Effects to load a preset. Starts it if it isn't running.
pub fn load(flavor: Flavor, name: &str) -> std::io::Result<()> {
    command(flavor)
        .args(["-l", name])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
}

pub fn version(flavor: Flavor) -> String {
    let out = match flavor {
        Flavor::Flatpak => Command::new("flatpak").args(["info", FLATPAK_ID]).output(),
        Flavor::Native => Command::new("easyeffects").arg("--version").output(),
    };
    let text = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    let v = text
        .lines()
        .find_map(|l| l.trim().strip_prefix("Version:").map(|v| v.trim().to_string()))
        .or_else(|| text.split_whitespace().last().map(str::to_string))
        .unwrap_or_default();
    format!("Easy Effects {v}").trim().to_string()
}

fn band_type(kind: FilterKind) -> &'static str {
    match kind {
        FilterKind::Peak => "Bell",
        FilterKind::LowShelf => "Lo-shelf",
        FilterKind::HighShelf => "Hi-shelf",
        FilterKind::LowPass => "Lo-pass",
        FilterKind::HighPass => "Hi-pass",
        FilterKind::Notch => "Notch",
        FilterKind::BandPass => "Bandpass",
    }
}

fn band_json(b: &Band) -> Value {
    json!({
        "type": band_type(b.kind),
        // Same biquad design as Equalizer APO, so curves match what the graph shows.
        "mode": "APO (DR)",
        "slope": "x1",
        "solo": false,
        "mute": false,
        "frequency": b.freq,
        "gain": if matches!(b.kind, FilterKind::Peak | FilterKind::LowShelf | FilterKind::HighShelf) { b.gain } else { 0.0 },
        "q": b.q,
        "width": 4.0,
    })
}

fn off_band() -> Value {
    json!({
        "type": "Off",
        "mode": "APO (DR)",
        "slope": "x1",
        "solo": false,
        "mute": false,
        "frequency": 1000.0,
        "gain": 0.0,
        "q": 1.0,
        "width": 4.0,
    })
}

/// Easy Effects' balance (-100..100, positive = quieter left) for a cut in dB
/// on one side.
fn balance_percent(balance_db: f32) -> f32 {
    let cut = balance_db.abs();
    let pct = 100.0 * (1.0 - 10f32.powf(-cut / 20.0));
    if balance_db > 0.0 { pct } else { 0.0 - pct }
}

/// The preset for an already resolved chain.
pub fn preset_json(r: &Resolved, bypass: bool, level_matched_bypass: bool) -> String {
    let bands: Vec<Band> = if bypass {
        Vec::new()
    } else {
        r.all().into_iter().filter(|b| b.enabled).take(MAX_BANDS).collect()
    };
    let gain = if bypass && !level_matched_bypass { 0.0 } else { r.preamp };
    // Easy Effects keeps the old settings of any band a preset doesn't mention,
    // so every slot in use is written, an empty one as an explicit "Off" band.
    let mut side = Map::new();
    for (i, b) in bands.iter().enumerate() {
        side.insert(format!("band{i}"), band_json(b));
    }
    // A fixed band count keeps the plugin from reconfiguring between presets,
    // which left the first band partly applied after a count change.
    for i in bands.len()..MAX_BANDS {
        side.insert(format!("band{i}"), off_band());
    }
    let balance = if bypass { 0.0 } else { balance_percent(r.balance) };
    let eq = json!({
        "bypass": false,
        "mode": "IIR",
        "num-bands": MAX_BANDS,
        "input-gain": gain + 0.0,
        "output-gain": 0.0,
        "balance": balance,
        "split-channels": false,
        "decramp": "Off",
        "pitch-left": 0.0,
        "pitch-right": 0.0,
        "left": Value::Object(side.clone()),
        "right": Value::Object(side),
    });
    let doc = json!({"output": {"blocklist": [], "plugins_order": ["equalizer#0"], "equalizer#0": eq}});
    serde_json::to_string_pretty(&doc).unwrap_or_default() + "\n"
}

/// The preset's name in Easy Effects: "Equinox — Bass Boost + Some Headphones",
/// so it is plain where it comes from and what it holds.
pub fn preset_name(state: &State) -> String {
    let eq = if state.bypass {
        Some("Off".to_string())
    } else {
        engine::eq_name(state, &state.global)
    };
    // The name becomes a file name.
    let eq = eq.map(|e| e.replace(['/', '\\', '\0'], "-"));
    match eq.as_deref().map(str::trim).filter(|e| !e.is_empty()) {
        Some(eq) => format!("{BASE_NAME} \u{2014} {eq}"),
        None => BASE_NAME.to_string(),
    }
}

/// Remembers which preset file equinox wrote last, so it can replace it without
/// touching anyone else's presets.
fn marker() -> PathBuf {
    crate::paths::dir().join("easyeffects-preset")
}

/// Name of the preset equinox wrote last.
pub fn current_name() -> String {
    std::fs::read_to_string(marker())
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| LEGACY_NAME.to_string())
}

pub fn file(dir: &std::path::Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.json"))
}

/// Write the state as an Easy Effects preset and load it when something changed.
/// Returns whether anything was written or renamed.
pub fn apply(dir: &std::path::Path, state: &State) -> std::io::Result<bool> {
    let (name, json, previous) = (preset_name(state), render(state), current_name());
    let path = file(dir, &name);
    let same = std::fs::read_to_string(&path).is_ok_and(|old| old == json);
    if same && previous == name {
        return Ok(false);
    }
    std::fs::write(&path, json)?;
    if previous != name {
        let _ = std::fs::remove_file(file(dir, &previous));
        let _ = std::fs::create_dir_all(crate::paths::dir());
        std::fs::write(marker(), &name)?;
    }
    if let Some(f) = flavor() {
        let _ = load(f, &name);
    }
    Ok(true)
}

/// What the whole state turns into, for the default output.
pub fn render(state: &State) -> String {
    preset_json(&engine::resolve(state, &state.global), state.bypass, state.settings.level_matched_bypass)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_a_valid_preset() {
        let mut s = State::default();
        s.global.profile = s.find_profile("bass boost");
        let text = render(&s);
        let v: Value = serde_json::from_str(&text).unwrap();
        let eq = &v["output"]["equalizer#0"];
        assert_eq!(v["output"]["plugins_order"][0], "equalizer#0");
        assert!(eq["input-gain"].as_f64().unwrap() < 0.0, "preamp lowers the input: {text}");
        assert_eq!(eq["num-bands"].as_u64().unwrap() as usize, MAX_BANDS);
        assert_eq!(eq["left"].as_object().unwrap().len(), MAX_BANDS);
        assert_eq!(eq["left"]["band2"]["type"], "Off");
        assert_eq!(eq["left"]["band0"]["type"], "Lo-shelf");
        assert_eq!(eq["left"], eq["right"]);
    }

    #[test]
    fn names_say_where_it_comes_from() {
        let mut s = State::default();
        s.global.profile = s.find_profile("bass boost");
        assert_eq!(preset_name(&s), "Equinox \u{2014} Bass Boost");
        s.global.correction = Some(crate::model::Correction {
            name: "Some/Headphones".into(),
            source: String::new(),
            filters: vec![],
            graphic: vec![],
        });
        assert_eq!(preset_name(&s), "Equinox \u{2014} Bass Boost + Some-Headphones");
        s.bypass = true;
        assert_eq!(preset_name(&s), "Equinox \u{2014} Off");
        s.bypass = false;
        s.global.profile = None;
        s.global.correction = None;
        assert_eq!(preset_name(&s), "Equinox");
    }

    #[test]
    fn bypass_is_flat() {
        let mut s = State::default();
        s.global.profile = s.find_profile("bass boost");
        s.bypass = true;
        s.settings.level_matched_bypass = false;
        let v: Value = serde_json::from_str(&render(&s)).unwrap();
        assert_eq!(v["output"]["equalizer#0"]["input-gain"], 0.0);
        // Every slot is explicit, so a previous preset's band can't linger.
        let left = v["output"]["equalizer#0"]["left"].as_object().unwrap();
        assert_eq!(left.len(), MAX_BANDS);
        assert!(left.values().all(|b| b["type"] == "Off"));
    }

    #[test]
    fn balance_maps_to_percent() {
        assert_eq!(balance_percent(0.0), 0.0);
        assert!(balance_percent(6.0) > 49.0 && balance_percent(6.0) < 51.0);
        assert!(balance_percent(-6.0) < -49.0);
    }
}
