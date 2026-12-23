//! Run the actual command line app with private state AND a fake APO directory.
use serde_json::Value;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("eqx-test-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir(&dir).unwrap();
        fs::create_dir(dir.join("apo")).unwrap();
        fs::write(dir.join("apo/config.txt"), "Include: equinox.txt\n").unwrap();
        Self(dir)
    }

    fn run(&self, args: &[&str], ok: bool) -> Vec<u8> {
        let out = Command::new(env!("CARGO_BIN_EXE_eqx"))
            .env("EQUINOX_HOME", &self.0)
            .env("EQUINOX_APO_CONFIG", self.0.join("apo"))
            .current_dir(&self.0)
            .arg("--json")
            .args(args)
            .output()
            .unwrap();
        assert_eq!(
            out.status.success(),
            ok,
            "{args:?}: {} {}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    }

    fn json(&self, args: &[&str]) -> Value {
        serde_json::from_slice(&self.run(args, true)).unwrap()
    }

    fn snapshot(&self) -> (Vec<u8>, Vec<u8>) {
        (
            fs::read(self.0.join("state.json")).unwrap(),
            fs::read(self.0.join("apo/equinox.txt")).unwrap(),
        )
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(windows)]
#[test]
fn scope_uses_the_tray_without_changing_eq() {
    let f = Fixture::new();
    assert_eq!(f.json(&["scope"])["enabled"], false);
    assert_eq!(f.json(&["scope"])["source"], "output");
    f.run(&["scope", "on"], false);
    f.run(&["scope", "bad-address"], false);
    f.json(&["setup", "new", "Studio"]);
    let (_, before) = f.snapshot();
    let config = f.json(&["scope", "192.168.10.3"]);
    assert_eq!(config["enabled"], true);
    assert_eq!(config["address"], "192.168.10.3");
    let input = f.json(&["scope", "input"]);
    assert_eq!(input["enabled"], true);
    assert_eq!(input["address"], config["address"]);
    assert_eq!(f.json(&["scope"])["source"], "input");
    assert_eq!(f.json(&["scope", "off"])["enabled"], false);
    assert_eq!(f.json(&["scope", "output"])["enabled"], false);
    assert_eq!(f.json(&["scope", "on"])["address"], "192.168.10.3");
    assert_eq!(f.json(&["scope"])["source"], "output");
    assert_eq!(f.snapshot().1, before);
}

#[cfg(windows)]
#[test]
fn failed_scope_off_survives_restart_and_unrelated_edits() {
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};
    let f = Fixture::new();
    f.json(&["scope", "192.168.10.3"]);
    f.json(&["scope", "input"]);
    let state = f.0.join("state.json");
    let old = fs::read(&state).unwrap();
    let reader = fs::OpenOptions::new()
        .read(true)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0)
        .open(&state)
        .unwrap();
    f.run(&["scope", "off"], false);
    drop(reader);
    assert_eq!(fs::read(&state).unwrap(), old);
    f.json(&["setup", "new", "Studio"]);
    let status = f.json(&["scope"]);
    assert_eq!(status["paused"], true);
    assert_eq!(status["enabled"], false);
    assert_eq!(f.json(&["scope", "output"])["enabled"], false);
    assert_eq!(f.json(&["scope", "on"])["enabled"], true);
    assert!(!f.0.join("rigol.paused").exists());
    fs::write(&state, b"{").unwrap();
    f.run(&["scope", "off"], false);
    assert!(f.0.join("rigol.paused").exists());
    assert_eq!(fs::read(&state).unwrap(), b"{");
}

#[cfg(windows)]
#[test]
fn choosing_microphone_source_does_not_restart_a_disabled_agent() {
    let f = Fixture::new();
    f.json(&["scope", "192.168.10.3"]);
    let path = f.0.join("state.json");
    let mut state: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    state["settings"]["agent"] = false.into();
    fs::write(&path, state.to_string()).unwrap();
    f.json(&["scope", "input"]);
    let new_state: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(new_state["settings"]["agent"], false);
    assert_eq!(new_state["settings"]["scope"]["source"], "input");
}

#[test]
fn inspection_and_invalid_edits_leave_files_intact() {
    let f = Fixture::new();
    f.json(&["band", "list"]);
    assert!(!f.0.join("state.json").exists());
    assert!(!f.0.join("apo/equinox.txt").exists());
    f.json(&["setup", "new", "Studio"]);
    let saved = f.snapshot();
    f.json(&["band", "list"]);
    for args in [
        &["tone", "--bass", "NaN"][..],
        &["preamp", "-inf"],
        &["balance", "inf"],
        &["band", "add", "pk", "100", "NaN", "1.4"],
    ] {
        f.run(args, false);
    }
    let mut invalid = f.json(&["setup", "export", "Studio"]);
    invalid["chain"]["strength"] = 2.0.into();
    fs::write(f.0.join("bad.json"), invalid.to_string()).unwrap();
    f.run(&["setup", "import", "bad.json"], false);
    assert_eq!(saved, f.snapshot());
}

#[test]
fn setups_survive_library_edits_and_bypass() {
    let f = Fixture::new();
    f.json(&["setup", "new", "Studio"]);
    f.json(&["tone", "--bass", "3"]);
    let studio = f.json(&["setup", "export", "Studio"]);
    assert_eq!(studio["profile"]["tone"]["bass"], 3.0);
    f.json(&["setup", "duplicate", "Studio"]);
    f.run(&["setup", "use", "Stud"], false);
    f.json(&["tone", "--bass", "-2"]);
    f.json(&["setup", "use", "Studio"]);
    f.json(&["tone", "-p", "Flat", "--bass", "7"]);
    assert_eq!(f.json(&["setup", "export", "Studio"]), studio);
    f.json(&["off"]);
    let bypassed = f.json(&["curve"]);
    assert_eq!(bypassed["bypassed"], true);
    assert!(bypassed["db"].as_array().unwrap().iter().all(|v| v == 0.0));
    let saved = f.json(&["curve", "--saved"]);
    assert_eq!(saved["bypassed"], false);
    assert!(saved["db"][0].as_f64().unwrap() > 2.0);
}

#[test]
fn broken_state_blocks_writes() {
    let f = Fixture::new();
    let path = f.0.join("state.json");
    fs::write(&path, "{").unwrap();
    f.run(&["on"], false);
    assert_eq!(fs::read_to_string(path).unwrap(), "{");
    assert!(!f.0.join("apo/equinox.txt").exists());
}
#[cfg(windows)]
#[test]
fn cli_reports_the_winning_bypass_rule() {
    use equinox::model::{Action, Rule, State, Trigger};
    let f = Fixture::new();
    let mut state = State::default();
    let id = state.new_id();
    state.rules.push(Rule {
        id,
        enabled: true,
        name: "Always".into(),
        trigger: Trigger::AppRunning { exe: "eqx.exe".into() },
        action: Action::Bypass { on: true },
    });
    fs::write(f.0.join("state.json"), serde_json::to_vec(&state).unwrap()).unwrap();
    let result = f.json(&["on"]);
    assert_eq!(result["saved_enabled"], true);
    assert_eq!(result["enabled"], false);
    assert_eq!(result["rule"], id);
    assert_eq!(f.json(&["curve"])["bypassed"], true);
}

#[test]
fn input_and_output_modes_are_independent_even_without_a_default_mic() {
    let f = Fixture::new();
    assert_eq!(f.json(&["status"])["input_mode"], "manual");
    assert_eq!(f.json(&["mode", "auto", "--mic", "default"])["input_mode"], "auto");
    let status = f.json(&["status"]);
    assert_eq!(status["input_mode"], "auto");
    assert_eq!(status["mode"], "global");
    f.json(&["mode", "auto"]);
    let status = f.json(&["status"]);
    assert_eq!(status["mode"], "auto");
    assert_eq!(status["input_mode"], "auto");
    let before = f.snapshot();
    f.run(&["mode", "global", "--mic", "default"], false);
    assert_eq!(before, f.snapshot());
    f.json(&["mode", "manual", "--mic", "default"]);
    let status = f.json(&["status"]);
    assert_eq!(status["input_mode"], "manual");
    assert_eq!(status["mode"], "auto");
}
