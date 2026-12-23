//! Equalizer APO is the system-wide audio hook: it runs inside the Windows
//! audio engine and re-reads its config folder on every change. equinox owns
//! one file there (`equinox.txt`) and points `config.txt` at it.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[cfg(windows)]
use winreg::RegKey;
#[cfg(windows)]
use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ};

pub const OUR_FILE: &str = "equinox.txt";
#[cfg(windows)]
const BACKUP: &str = "config.before-equinox.txt";
#[cfg(windows)]
const INCLUDE: &str = "Include: equinox.txt";

/// `EQUINOX_APO_CONFIG` is set: write a plain config file there and leave the real audio setup alone.
pub fn redirected() -> bool {
    std::env::var_os("EQUINOX_APO_CONFIG").is_some()
}

#[derive(Clone, Debug)]
pub struct Apo {
    pub install: PathBuf,
    pub config: PathBuf,
    pub version: String,
}

pub fn detect() -> Option<Apo> {
    // `EQUINOX_APO_CONFIG` points a test copy at a scratch folder, so it can't
    // touch the config the audio engine is really using.
    if let Some(dir) = std::env::var_os("EQUINOX_APO_CONFIG") {
        let dir = PathBuf::from(dir);
        return dir.is_dir().then(|| Apo {
            install: dir.clone(),
            config: dir,
            version: "test".into(),
        });
    }
    #[cfg(not(windows))]
    return detect_easyeffects();
    #[cfg(windows)]
    detect_windows()
}

/// Linux: the Easy Effects preset folder stands in for Equalizer APO's config folder.
#[cfg(not(windows))]
fn detect_easyeffects() -> Option<Apo> {
    use crate::easyeffects as ee;
    use std::sync::OnceLock;
    static FOUND: OnceLock<Option<(ee::Flavor, String)>> = OnceLock::new();
    let (flavor, version) = FOUND.get_or_init(|| ee::flavor().map(|f| (f, ee::version(f)))).clone()?;
    let dir = ee::preset_dir(flavor);
    std::fs::create_dir_all(&dir).ok()?;
    Some(Apo {
        install: dir.clone(),
        config: dir,
        version,
    })
}

#[cfg(windows)]
fn detect_windows() -> Option<Apo> {
    let key = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(r"SOFTWARE\EqualizerAPO", KEY_READ)
        .ok()?;
    let install: String = key.get_value("InstallPath").ok()?;
    let config: String = key.get_value("ConfigPath").unwrap_or_else(|_| format!(r"{install}\config"));
    let version: String = key
        .get_value::<String, _>("Start Menu Folder")
        .ok()
        .and_then(|s| s.rsplit(' ').next().map(str::to_string))
        .unwrap_or_default();
    let apo = Apo {
        install: install.into(),
        config: config.into(),
        version,
    };
    apo.config.is_dir().then_some(apo)
}

/// Endpoint GUIDs (lowercase) that Equalizer APO is installed on.
#[cfg(not(windows))]
pub fn installed_endpoints() -> HashSet<String> {
    HashSet::new()
}

#[cfg(windows)]
pub fn installed_endpoints() -> HashSet<String> {
    RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(r"SOFTWARE\EqualizerAPO\Child APOs", KEY_READ)
        .map(|k| k.enum_keys().flatten().map(|s| s.to_ascii_lowercase()).collect())
        .unwrap_or_default()
}

impl Apo {
    pub fn main_config(&self) -> PathBuf {
        self.config.join("config.txt")
    }

    /// Name of the file equinox writes, without its extension: the preset's name in Easy Effects.
    pub fn preset_name(&self) -> String {
        self.our_file().file_stem().unwrap_or_default().to_string_lossy().into_owned()
    }

    pub fn our_file(&self) -> PathBuf {
        #[cfg(not(windows))]
        if !redirected() {
            return crate::easyeffects::file(&self.config, &crate::easyeffects::current_name());
        }
        self.config.join(OUR_FILE)
    }

    /// Equalizer APO's own installer for picking devices (needs admin).
    pub fn device_selector(&self) -> PathBuf {
        let ds = self.install.join("DeviceSelector.exe");
        if ds.exists() { ds } else { self.install.join("Configurator.exe") }
    }

    /// config.txt includes our file on an active line.
    #[cfg(windows)]
    pub fn hooked(&self) -> bool {
        std::fs::read_to_string(self.main_config()).is_ok_and(|t| active_lines(&t).any(|l| l.eq_ignore_ascii_case(INCLUDE)))
    }

    #[cfg(windows)]
    /// Other active lines in config.txt (another EQ app would stack with ours).
    pub fn foreign_lines(&self) -> Vec<String> {
        std::fs::read_to_string(self.main_config())
            .map(|t| {
                active_lines(&t)
                    .filter(|l| !l.eq_ignore_ascii_case(INCLUDE))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    }

    #[cfg(windows)]
    /// Make config.txt load only equinox, keeping a backup of what was there.
    pub fn take_control(&self) -> std::io::Result<()> {
        let main = self.main_config();
        let backup = self.config.join(BACKUP);
        if main.exists() && !backup.exists() {
            std::fs::copy(&main, &backup)?;
        }
        if !self.our_file().exists() {
            std::fs::write(self.our_file(), "")?;
        }
        std::fs::write(
            &main,
            format!("# Managed by equinox. Your previous config is saved as {BACKUP};\n# `eqx apo release` puts it back.\n{INCLUDE}\n"),
        )
    }

    #[cfg(windows)]
    /// Restore the config.txt from before equinox took over.
    pub fn release(&self) -> std::io::Result<()> {
        let main = self.main_config();
        let backup = self.config.join(BACKUP);
        if backup.exists() {
            std::fs::copy(&backup, &main)?;
            std::fs::remove_file(&backup)?;
        } else {
            let text = std::fs::read_to_string(&main).unwrap_or_default();
            let kept: Vec<&str> = text.lines().filter(|l| !l.trim().eq_ignore_ascii_case(INCLUDE)).collect();
            std::fs::write(&main, kept.join("\n") + "\n")?;
        }
        Ok(())
    }

    /// Write our config if it changed. Returns whether a write happened.
    pub fn write(&self, text: &str) -> std::io::Result<bool> {
        write_if_changed(&self.our_file(), text)
    }

    /// The preset exists, so Easy Effects can load it.
    #[cfg(not(windows))]
    pub fn hooked(&self) -> bool {
        self.our_file().exists()
    }

    /// Nothing else shares the chain on Linux.
    #[cfg(not(windows))]
    pub fn foreign_lines(&self) -> Vec<String> {
        Vec::new()
    }

    /// Make Easy Effects use the equinox preset now.
    #[cfg(not(windows))]
    pub fn take_control(&self) -> std::io::Result<()> {
        if !self.our_file().exists() {
            std::fs::write(self.our_file(), "")?;
        }
        match crate::easyeffects::flavor().filter(|_| !redirected()) {
            Some(f) => crate::easyeffects::load(f, &crate::easyeffects::current_name()),
            None => Ok(()),
        }
    }

    /// Easy Effects keeps whatever preset the user picks next; nothing to restore.
    #[cfg(not(windows))]
    pub fn release(&self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(windows)]
fn active_lines(text: &str) -> impl Iterator<Item = &str> {
    text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#'))
}

fn write_if_changed(path: &Path, text: &str) -> std::io::Result<bool> {
    if std::fs::read_to_string(path).is_ok_and(|old| old == text) {
        return Ok(false);
    }
    // APO watches this file while we edit. Keep the last complete EQ if
    // writing the replacement or renaming it over the live file fails.
    crate::model::write_atomic(path, text.as_bytes())?;
    Ok(true)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn blocked_replacement_preserves_the_last_complete_eq() {
        use std::os::windows::fs::OpenOptionsExt;
        use windows::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};

        let dir = std::env::temp_dir().join(format!(
            "equinox-apo-replace-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join(OUR_FILE);
        let original = "Preamp: -3 dB\n";
        let next = "Preamp: -8 dB\n";
        assert!(write_if_changed(&path, original).unwrap());

        // Allow direct writes but deny deletion/rename, like a Windows reader
        // without FILE_SHARE_DELETE. An in-place fallback would lose the EQ.
        let reader = std::fs::OpenOptions::new()
            .read(true)
            .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0)
            .open(&path)
            .unwrap();
        assert!(!write_if_changed(&path, original).unwrap());
        assert!(write_if_changed(&path, next).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        drop(reader);
        assert!(write_if_changed(&path, next).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), next);
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn take_control_and_release_round_trip() {
        let dir = std::env::temp_dir().join(format!("equinox-apo-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let original = "Preamp: -3 dB\nInclude: peace.txt\n";
        std::fs::write(dir.join("config.txt"), original).unwrap();
        let a = Apo {
            install: dir.clone(),
            config: dir.clone(),
            version: "test".into(),
        };

        assert!(!a.hooked());
        assert_eq!(a.foreign_lines(), vec!["Preamp: -3 dB", "Include: peace.txt"]);
        a.take_control().unwrap();
        assert!(a.hooked());
        assert!(a.foreign_lines().is_empty());
        assert!(a.write("Filter: ON PK Fc 100 Hz Gain 1 dB Q 1\n").unwrap());
        assert!(
            !a.write("Filter: ON PK Fc 100 Hz Gain 1 dB Q 1\n").unwrap(),
            "unchanged text is not rewritten"
        );
        // A second take-over must not overwrite the original backup.
        a.take_control().unwrap();
        a.release().unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("config.txt")).unwrap(), original);
        assert!(!a.hooked());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
