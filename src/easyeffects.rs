//! Easy Effects backend (Linux). State -> an Easy Effects output preset
//! (`equinox.json`), loaded with `easyeffects -l equinox`. Works with the
//! Flatpak and the native package; the Flatpak is preferred when installed.

use std::path::PathBuf;
use std::process::Command;

use serde_json::{Map, Value, json};

use crate::engine::{self, Resolved};
use crate::model::{Band, FilterKind, Mode, State, Target};

/// Shown in Easy Effects before the name of what is applied.
pub const BASE_NAME: &str = "Equinox";
/// Shown before the name of what is applied to the microphone. It differs from
/// [`BASE_NAME`] because `easyeffects -l` finds a preset by name across both kinds.
pub const MIC_BASE_NAME: &str = "Equinox Mic";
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
    crate::proc::output(Command::new("flatpak").args(["info", FLATPAK_ID]), crate::proc::QUICK).is_some()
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

/// Folder Easy Effects reads microphone (input) presets from.
pub fn input_preset_dir(flavor: Flavor) -> PathBuf {
    data_dir(flavor).join("input")
}

/// Which side of Easy Effects a preset is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Output,
    Input,
}

impl Kind {
    fn key(self) -> &'static str {
        match self {
            Kind::Output => "output",
            Kind::Input => "input",
        }
    }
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

/// Ask Easy Effects to load a preset (it starts if it isn't running) and wait for it,
/// one load at a time so quick changes can't overlap. A load that hangs is killed after 20 s.
pub fn load_wait(flavor: Flavor, name: &str) {
    static ORDER: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _turn = ORDER.lock().unwrap_or_else(|e| e.into_inner());
    let mut cmd = command(flavor);
    cmd.args(["-l", name]);
    crate::proc::output(&mut cmd, std::time::Duration::from_secs(20));
}

/// [`load_wait`] in the background, for the app.
pub fn load(flavor: Flavor, name: &str) -> std::io::Result<()> {
    let name = name.to_string();
    std::thread::Builder::new()
        .name("easyeffects-load".into())
        .spawn(move || load_wait(flavor, &name))?;
    Ok(())
}

pub fn version(flavor: Flavor) -> String {
    let text = match flavor {
        Flavor::Flatpak => crate::proc::text(Command::new("flatpak").args(["info", FLATPAK_ID]), crate::proc::QUICK),
        Flavor::Native => crate::proc::text(Command::new("easyeffects").arg("--version"), crate::proc::QUICK),
    }
    .unwrap_or_default();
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
    json_for(Kind::Output, r, bypass, level_matched_bypass)
}

fn json_for(kind: Kind, r: &Resolved, bypass: bool, level_matched_bypass: bool) -> String {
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
    let doc = json!({ kind.key(): {"blocklist": [], "plugins_order": ["equalizer#0"], "equalizer#0": eq}});
    serde_json::to_string_pretty(&doc).unwrap_or_default() + "\n"
}

/// The preset's name in Easy Effects: "Equinox — Bass Boost + Some Headphones",
/// so it is plain where it comes from and what it holds.
pub fn preset_name(state: &State) -> String {
    name_for(BASE_NAME, state.bypass, engine::eq_name(state, output_chain(state)))
}

fn name_for(base: &str, bypass: bool, eq: Option<String>) -> String {
    let eq = if bypass { Some("Off".to_string()) } else { eq };
    // The name becomes a file name.
    let eq = eq.map(|e| e.replace(['/', '\\', '\0'], "-"));
    match eq.as_deref().map(str::trim).filter(|e| !e.is_empty()) {
        Some(eq) => format!("{base} \u{2014} {eq}"),
        None => base.to_string(),
    }
}

/// Remembers which preset file equinox wrote last, so it can replace it without
/// touching anyone else's presets.
fn marker(kind: Kind) -> PathBuf {
    crate::paths::dir().join(match kind {
        Kind::Output => "easyeffects-preset",
        Kind::Input => "easyeffects-mic-preset",
    })
}

fn last_written(kind: Kind) -> Option<String> {
    std::fs::read_to_string(marker(kind)).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// Name of the output preset equinox wrote last.
pub fn current_name() -> String {
    last_written(Kind::Output).unwrap_or_else(|| LEGACY_NAME.to_string())
}

/// Name of the microphone preset equinox wrote last, if it ever wrote one.
pub fn current_mic_name() -> Option<String> {
    last_written(Kind::Input)
}

pub fn file(dir: &std::path::Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.json"))
}

/// Write through a temp file and a rename, so Easy Effects never reads half a preset.
fn write_atomic(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// Write `json` as the preset `name` in `dir` and load it when something changed.
/// Returns whether anything was written or renamed.
fn write_preset(kind: Kind, dir: &std::path::Path, name: &str, json: &str, previous: &str) -> std::io::Result<bool> {
    let path = file(dir, name);
    let same = std::fs::read_to_string(&path).is_ok_and(|old| old == json);
    if same && previous == name {
        return Ok(false);
    }
    std::fs::create_dir_all(dir)?;
    write_atomic(&path, json)?;
    if previous != name {
        let _ = std::fs::remove_file(file(dir, previous));
        let _ = std::fs::create_dir_all(crate::paths::dir());
        write_atomic(&marker(kind), name)?;
    }
    if let Some(f) = flavor() {
        let _ = load(f, name);
    }
    Ok(true)
}

/// Write the state as an Easy Effects preset and load it when something changed.
/// Returns whether anything was written or renamed.
pub fn apply(dir: &std::path::Path, state: &State) -> std::io::Result<bool> {
    write_preset(Kind::Output, dir, &preset_name(state), &render(state), &current_name())
}

/// The chain Easy Effects should put on the output: the shared one, or the
/// default output's own when a setup is kept per device.
fn output_chain(state: &State) -> &crate::model::Chain {
    if state.mode == Mode::Global {
        return &state.global;
    }
    crate::sys::default_output().map_or(&state.global, |id| state.chain(&Target::Device(id)))
}

/// The chain Easy Effects should put on the microphone: the default one's.
/// Easy Effects processes a single input at a time, so only one chain can be live.
fn mic_chain(state: &State) -> Option<(String, &crate::model::Chain)> {
    let id = crate::sys::default_input()?;
    state.mic(&id)?;
    let chain = state.chain(&Target::Mic(id.clone()));
    Some((id, chain))
}

/// The microphone preset for the default input, or `None` when equinox never
/// touched it (then the user's own Easy Effects input setup is left alone).
pub fn mic_preset(state: &State) -> Option<(String, String)> {
    let (_, chain) = mic_chain(state)?;
    let flat = chain == &crate::model::Chain::FLAT;
    if flat && last_written(Kind::Input).is_none() {
        return None;
    }
    let r = engine::resolve(state, chain);
    let name = name_for(MIC_BASE_NAME, state.mic_bypass, engine::eq_name(state, chain));
    let json = json_for(Kind::Input, &r, state.mic_bypass, state.settings.level_matched_bypass);
    Some((name, json))
}

/// Write the default microphone's chain as an Easy Effects input preset.
pub fn apply_mic(state: &State) -> std::io::Result<bool> {
    let (Some(f), Some((name, json))) = (flavor(), mic_preset(state)) else {
        return Ok(false);
    };
    let previous = last_written(Kind::Input).unwrap_or_default();
    write_preset(Kind::Input, &input_preset_dir(f), &name, &json, &previous)
}

/// What the whole state turns into, for the default output.
pub fn render(state: &State) -> String {
    preset_json(&engine::resolve(state, output_chain(state)), state.bypass, state.settings.level_matched_bypass)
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
    fn microphone_preset_is_an_input_preset() {
        let mut s = State::default();
        s.global.profile = s.find_profile("bass boost");
        let mut chain = crate::model::Chain::FLAT;
        chain.profile = s.find_profile_in("voice clarity", Some(true));
        let r = engine::resolve(&s, &chain);
        let v: Value = serde_json::from_str(&json_for(Kind::Input, &r, false, false)).unwrap();
        assert!(v.get("output").is_none());
        assert_eq!(v["input"]["plugins_order"][0], "equalizer#0");
        let left = v["input"]["equalizer#0"]["left"].as_object().unwrap();
        assert!(left.values().any(|b| b["type"] == "Hi-pass"), "{left:?}");
        assert_ne!(MIC_BASE_NAME, BASE_NAME, "`-l` finds presets by name across both kinds");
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
