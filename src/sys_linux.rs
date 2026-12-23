//! Linux counterparts of the helpers in `sys.rs`: the default PipeWire/Pulse
//! sink, running processes, a single-instance lock, autostart and so on.

use std::collections::HashSet;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const WINDOW_TITLE: &str = "equinox";
pub const AGENT_MUTEX: &str = "equinox-agent";
pub const APP_MUTEX: &str = "equinox-app";

/// Nothing to initialise on Linux.
pub fn com_init() {}

fn pactl(args: &[&str]) -> Option<String> {
    let s = crate::proc::text(Command::new("pactl").args(args), crate::proc::QUICK)?.trim().to_string();
    (!s.is_empty()).then_some(s)
}

/// Name of the default sink.
pub fn default_output() -> Option<String> {
    pactl(&["get-default-sink"])
}

/// Name of the default source.
pub fn default_input() -> Option<String> {
    pactl(&["get-default-source"])
}

/// Endpoints are addressed by their sink/source name on Linux.
pub fn endpoint_id(guid: &str, _capture: bool) -> String {
    guid.to_string()
}

pub fn endpoint_guid(id: &str) -> String {
    id.to_string()
}

/// Lowercase names of every running process.
pub fn processes() -> HashSet<String> {
    let mut out = HashSet::new();
    if let Ok(dir) = std::fs::read_dir("/proc") {
        for e in dir.flatten() {
            if e.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit())
                && let Ok(name) = std::fs::read_to_string(e.path().join("comm"))
            {
                out.insert(name.trim().to_lowercase());
            }
        }
    }
    out
}

/// Holds an exclusive lock on a file for the life of the process.
pub struct Instance(#[allow(dead_code)] std::fs::File);

/// Lock name, made unique per data folder when `EQUINOX_HOME` is set.
pub fn scoped(name: &str) -> String {
    match std::env::var_os("EQUINOX_HOME") {
        Some(home) => {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            home.hash(&mut h);
            format!("{name}-{:x}", h.finish())
        }
        None => name.to_string(),
    }
}

fn lock_path(name: &str) -> PathBuf {
    let base = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join(format!("{}.lock", scoped(name)))
}

fn try_lock(name: &str) -> Option<std::fs::File> {
    let f = std::fs::OpenOptions::new().create(true).write(true).truncate(false).open(lock_path(name)).ok()?;
    (unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0).then_some(f)
}

pub fn single_instance(name: &str) -> Option<Instance> {
    try_lock(name).map(Instance)
}

pub fn agent_running() -> bool {
    try_lock(AGENT_MUTEX).is_none()
}

/// No way to raise another window portably (Wayland); the caller opens a new one.
pub fn focus_app_window() -> bool {
    false
}

pub fn open_app() {
    let _ = Command::new(std::env::current_exe().unwrap_or_else(|_| "equinox".into())).spawn();
}

/// There is no tray agent on Linux yet.
pub fn start_agent() -> std::io::Result<()> {
    Ok(())
}

/// No elevation is needed: Easy Effects runs as the user.
pub fn run_elevated(_path: &Path) -> bool {
    false
}

pub fn open_path(path: &Path) {
    let _ = Command::new("xdg-open").arg(path).spawn();
}

fn autostart_file() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(std::env::temp_dir);
    base.join("autostart").join("equinox.desktop")
}

pub fn autostart_enabled() -> bool {
    autostart_file().exists()
}

/// Starts equinox at sign-in through an XDG autostart entry.
pub fn set_autostart(on: bool) -> std::io::Result<()> {
    let f = autostart_file();
    if !on {
        return match std::fs::remove_file(&f) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    if let Some(dir) = f.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // The installed copy outlives a build folder, so prefer it when it exists.
    let installed = std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/bin/eqx")).filter(|p| p.is_file());
    let eqx = match installed {
        Some(p) => p,
        None => std::env::current_exe()?.with_file_name("eqx"),
    };
    // The window stays closed: `eqx reload` just starts Easy Effects with the equinox preset,
    // after a short wait for the audio server to come up.
    std::fs::write(
        f,
        format!(
            "[Desktop Entry]\nType=Application\nName=equinox EQ at login\nExec=sh -c 'sleep 5; exec \"{}\" reload'\nX-GNOME-Autostart-enabled=true\n",
            eqx.display()
        ),
    )
}

/// The binaries run from wherever they were installed.
pub fn install_dir() -> PathBuf {
    std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_default()
}

/// Keeps the autostart entry pointing at a program that still exists.
pub fn refresh_install() -> std::io::Result<()> {
    if autostart_enabled() { set_autostart(true) } else { Ok(()) }
}

pub fn stop_agent() {}

pub fn on_user_path(dir: &Path) -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d == dir))
}

/// The package manager or the user puts `eqx` on PATH on Linux.
pub fn add_to_user_path(_dir: &Path) -> std::io::Result<()> {
    Ok(())
}

/// Minutes since local midnight.
pub fn local_minutes() -> u32 {
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut tm);
        tm.tm_hour as u32 * 60 + tm.tm_min as u32
    }
}
