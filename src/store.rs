//! Coordinate the GUI, tray and CLI. Keep the last snapshot for a three-way
//! merge. Never replace a file we couldn't read or silently resolve a conflict.
use std::fs::{self, File, OpenOptions};
use std::io::{self, Error, ErrorKind};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::model::{State, write_atomic};

/// Open `path` so that no one else can until the handle closes, even on process
/// exit. `Ok(None)` means another holder has it.
#[cfg(windows)]
fn open_exclusive(path: &Path) -> io::Result<Option<File>> {
    use std::os::windows::fs::OpenOptionsExt;
    match OpenOptions::new().create(true).truncate(false).write(true).share_mode(0).open(path) {
        Err(e) if e.raw_os_error() == Some(32) => Ok(None),
        other => other.map(Some),
    }
}

#[cfg(not(windows))]
fn open_exclusive(path: &Path) -> io::Result<Option<File>> {
    use std::os::fd::AsRawFd;
    let file = OpenOptions::new().create(true).truncate(false).write(true).open(path)?;
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        return Ok(Some(file));
    }
    match Error::last_os_error() {
        e if e.kind() == ErrorKind::WouldBlock => Ok(None),
        e => Err(e),
    }
}

pub struct Store {
    path: PathBuf,
    saved: State,
    modified: Option<SystemTime>,
}

impl Default for Store {
    fn default() -> Self {
        Self {
            path: crate::paths::state_file(),
            saved: State::default(),
            modified: None,
        }
    }
}

impl Store {
    pub fn open() -> io::Result<Self> {
        let mut store = Store::default();
        store.reload()?;
        Ok(store)
    }

    pub fn saved(&self) -> &State {
        &self.saved
    }

    pub fn changed(&self) -> bool {
        fs::metadata(&self.path).and_then(|m| m.modified()).ok() != self.modified
    }

    fn read(&self) -> io::Result<(State, Option<SystemTime>)> {
        let mut file = match File::open(&self.path) {
            Err(e) if e.kind() == ErrorKind::NotFound && self.modified.is_none() => return Ok((State::default(), None)),
            other => other?,
        };
        let stamp = file.metadata()?.modified()?;
        let mut s: State = serde_json::from_reader(io::BufReader::new(&mut file)).map_err(|e| {
            Error::new(
                ErrorKind::InvalidData,
                format!("Cannot read state.json ({e}). Original file preserved."),
            )
        })?;
        // Old files can still link a following endpoint to an inactive setup.
        for device in s.devices.iter_mut().filter(|d| d.follow_global) {
            device.active_setup = None;
        }
        s.seed_mic_presets();
        s.sync_setups();
        s.validate().map_err(|e| Error::new(ErrorKind::InvalidData, e))?;
        Ok((s, Some(stamp)))
    }

    pub fn reload(&mut self) -> io::Result<()> {
        (self.saved, self.modified) = self.read()?;
        Ok(())
    }

    // Never delete the shared lock file between writers.
    fn lock(&self) -> io::Result<File> {
        fs::create_dir_all(self.path.parent().unwrap())?;
        let path = self.path.with_extension("lock");
        for _ in 0..40 {
            match open_exclusive(&path)? {
                Some(file) => return Ok(file),
                None => std::thread::sleep(Duration::from_millis(5)),
            }
        }
        Err(Error::new(ErrorKind::WouldBlock, "Another Equinox window is saving. Please retry."))
    }

    /// Returns true if an external edit was incorporated.
    pub fn save(&mut self, local: &mut State) -> io::Result<bool> {
        self.save_inner(local, false)
    }

    /// A route change must save precisely the requested destination. A source
    /// selection while paused must not re-enable the last saved feed.
    pub fn save_scope(&mut self, local: &mut State, paused: bool, connect: bool) -> io::Result<bool> {
        if paused && !connect {
            local.settings.scope.enabled = false;
        }
        self.save_inner(local, true)
    }

    fn save_inner(&mut self, local: &mut State, explicit_route: bool) -> io::Result<bool> {
        local.sync_setups();
        local.validate().map_err(|e| Error::new(ErrorKind::InvalidInput, e))?;
        let _lock = self.lock()?;
        let (disk, stamp) = self.read()?;
        let external = disk != self.saved;
        let next = if external {
            merge(&self.saved, local, &disk)?
        } else {
            local.clone()
        };
        if explicit_route && next.settings.scope != local.settings.scope {
            return Err(conflict());
        }
        if next != disk || stamp.is_none() {
            write_atomic(&self.path, &serde_json::to_vec_pretty(&next)?)?;
            self.modified = Some(fs::metadata(&self.path)?.modified()?);
        } else {
            self.modified = stamp;
        }
        if external {
            *local = next.clone();
        }
        self.saved = next;
        Ok(external)
    }

    /// Held by the editor across a drag and the short autosave delay.
    pub fn preview_lock(&self) -> io::Result<File> {
        fs::create_dir_all(self.path.parent().unwrap())?;
        open_exclusive(&self.path.with_extension("preview"))?
            .ok_or_else(|| Error::new(ErrorKind::WouldBlock, "Another Equinox window is editing."))
    }

    /// A preview or delayed tray tick cannot publish over a newer commit.
    pub fn publish<T>(&self, publish: impl FnOnce() -> T) -> io::Result<T> {
        let _lock = self.lock()?;
        if self.changed() {
            return Err(Error::other("Settings changed elsewhere. Waiting for refresh."));
        }
        Ok(publish())
    }
}

fn conflict() -> Error {
    Error::new(
        ErrorKind::AlreadyExists,
        "Conflicting changes in another window. Reload before editing again.",
    )
}

fn choose<T: PartialEq + Clone>(base: &T, local: &T, disk: &T) -> io::Result<T> {
    if local == base {
        Ok(disk.clone())
    } else if disk == base || local == disk {
        Ok(local.clone())
    } else {
        Err(conflict())
    }
}

// A device, setup or profile is one editing unit. Preserve insertion order.
fn rows<T: PartialEq + Clone>(base: &[T], local: &[T], disk: &[T], same: impl Fn(&T, &T) -> bool) -> io::Result<Vec<T>> {
    let mut result = Vec::new();
    for row in disk.iter().chain(local.iter().filter(|l| !disk.iter().any(|d| same(l, d)))) {
        let find = |items: &[T]| items.iter().find(|x| same(x, row)).cloned();
        if let Some(value) = choose(&find(base), &find(local), &find(disk))? {
            result.push(value);
        }
    }
    Ok(result)
}

fn merge(base: &State, local: &State, disk: &State) -> io::Result<State> {
    let mut next = disk.clone();
    macro_rules! field {
        ($name:ident) => {
            next.$name = choose(&base.$name, &local.$name, &disk.$name)?
        };
    }
    field!(bypass);
    field!(mic_bypass);
    // A tray source selection and a GUI preference can be saved together.
    // Keep source, destination and enabled atomic to avoid accidentally
    // sending microphone data to a concurrently edited address.
    let settings = |s: &State| {
        let mut prefs = s.settings.clone();
        let route = std::mem::take(&mut prefs.scope);
        (prefs, route)
    };
    let (b, base_scope) = settings(base);
    let (l, local_scope) = settings(local);
    let (d, disk_scope) = settings(disk);
    next.settings = choose(&b, &l, &d)?;
    next.settings.scope = choose(&base_scope, &local_scope, &disk_scope)?;
    field!(mode);
    field!(input_auto);
    field!(rules);
    field!(active_setup);
    field!(global);
    // Two writers allocating from the same ID space must retry, even if they
    // created different kinds of object.
    if local.next_id != base.next_id && disk.next_id != base.next_id && local != disk {
        return Err(conflict());
    }
    field!(next_id);
    next.auto_outputs = rows(&base.auto_outputs, &local.auto_outputs, &disk.auto_outputs, |a, b| {
        a.id.eq_ignore_ascii_case(&b.id)
    })?;
    next.auto_inputs = rows(&base.auto_inputs, &local.auto_inputs, &disk.auto_inputs, |a, b| {
        a.id.eq_ignore_ascii_case(&b.id)
    })?;
    next.devices = rows(&base.devices, &local.devices, &disk.devices, |a, b| a.id == b.id)?;
    next.mics = rows(&base.mics, &local.mics, &disk.mics, |a, b| a.id == b.id)?;
    next.profiles = rows(&base.profiles, &local.profiles, &disk.profiles, |a, b| a.id == b.id)?;
    next.setups = rows(&base.setups, &local.setups, &disk.setups, |a, b| a.id == b.id)?;
    // A concurrent selection must not resurrect a deleted setup or overwrite
    // a newer chain when sync_setups runs. At most one target owns each setup.
    let mut owners = std::collections::HashSet::new();
    for (id, chain, mic) in std::iter::once((next.active_setup, &next.global, false))
        .chain(
            next.devices
                .iter()
                .filter(|d| !d.follow_global)
                .map(|d| (d.active_setup, &d.chain, false)),
        )
        .chain(next.mics.iter().map(|d| (d.active_setup, &d.chain, true)))
    {
        if let Some(id) = id
            && (!owners.insert(id) || next.setup(id).is_none_or(|s| s.mic != mic || s.chain != *chain))
        {
            return Err(conflict());
        }
    }
    for rule in &next.rules {
        use crate::model::Action;
        match rule.action {
            Action::UseSetup { setup, .. } if next.setup(setup).is_none() => return Err(conflict()),
            Action::UseProfile { profile, .. } if next.profile(profile).is_none() => return Err(conflict()),
            _ => {}
        }
    }
    next.sync_setups();
    // Reject a merge that could orphan a profile.
    for chain in std::iter::once(&next.global)
        .chain(next.devices.iter().chain(&next.mics).map(|d| &d.chain))
        .chain(next.setups.iter().map(|s| &s.chain))
    {
        if chain.profile.is_some_and(|id| next.profile(id).is_none()) {
            return Err(conflict());
        }
    }
    next.validate().map_err(|e| Error::new(ErrorKind::InvalidInput, e))?;
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn deleted_or_modified_setup_cannot_be_reactivated_by_a_stale_writer() {
        use crate::model::Target;
        let mut base = State::default();
        let id = base.add_setup(&Target::Global, "Studio");
        base.add_setup(&Target::Global, "Work");
        let mut local = base.clone();
        local.apply_setup(&Target::Global, id);
        let mut disk = base.clone();
        disk.delete_setup(id);
        assert!(merge(&base, &local, &disk).is_err());
        assert!(merge(&base, &disk, &local).is_err());

        let mut disk = base.clone();
        disk.setups.iter_mut().find(|s| s.id == id).unwrap().chain.balance = 2.0;
        assert!(merge(&base, &local, &disk).is_err());
    }

    #[test]
    fn concurrent_input_and_output_assignments_merge_without_losing_either() {
        use crate::model::{Mode, Target};
        let mut base = State::default();
        let music = base.add_setup(&Target::Global, "Music");
        let voice = base.add_setup(&Target::Mic("studio".into()), "Voice");
        base.sync_setups();
        let mut local = base.clone();
        let mut disk = base.clone();
        local.input_auto = true;
        local.assign(&Target::Mic("mic".into()), "Mic", Some(voice));
        disk.mode = Mode::Auto;
        disk.assign_output("out", "Headphones", Some(music));
        for next in [merge(&base, &local, &disk).unwrap(), merge(&base, &disk, &local).unwrap()] {
            assert!(next.input_auto && next.mode == Mode::Auto);
            assert_eq!(next.auto_input("mic").unwrap().setup, Some(voice));
            assert_eq!(next.auto_output("out").unwrap().setup, Some(music));
        }
        disk.delete_setup(voice);
        assert!(merge(&base, &local, &disk).is_err());
    }

    #[test]
    fn scope_edits_merge_with_display_preferences_but_conflict_with_other_route_edits() {
        let mut base = State::default();
        base.settings.scope.address = Some("192.168.10.3".parse().unwrap());
        base.settings.scope.enabled = true;
        let mut tray = base.clone();
        tray.settings.scope.source = crate::scope::Source::Input;
        let mut gui = base.clone();
        gui.settings.accent = [13, 128, 191];
        for next in [merge(&base, &tray, &gui).unwrap(), merge(&base, &gui, &tray).unwrap()] {
            assert_eq!(next.settings.scope, tray.settings.scope);
            assert_eq!(next.settings.accent, gui.settings.accent);
        }
        gui.settings.scope.address = Some("192.168.10.4".parse().unwrap());
        assert!(merge(&base, &tray, &gui).is_err());
    }

    #[test]
    fn concurrent_edits_and_unreadable_data() {
        let dir = std::env::temp_dir().join(format!("equinox-store-{}-{:?}", std::process::id(), std::thread::current().id()));
        let path = dir.join("state.json");
        let mut gui = Store {
            path: path.clone(),
            ..Default::default()
        };
        let mut cli = Store {
            path: path.clone(),
            ..Default::default()
        };
        let mut a = gui.saved.clone();
        let mut b = cli.saved.clone();
        b.bypass = true;
        cli.save(&mut b).unwrap();
        let preview = gui.preview_lock().unwrap();
        assert!(cli.preview_lock().is_err());
        drop(preview);
        assert!(cli.preview_lock().is_ok());
        assert!(gui.publish(|| panic!("stale publisher")).is_err());
        a.global.balance = 2.5;
        assert!(gui.save(&mut a).unwrap());
        assert!(a.bypass);
        assert_eq!(a.global.balance, 2.5);
        b.global.balance = -4.0;
        assert_eq!(cli.save(&mut b).unwrap_err().kind(), ErrorKind::AlreadyExists);
        cli.reload().unwrap();
        assert_eq!(cli.saved, a);
        fs::write(&path, "broken").unwrap();
        assert!(gui.reload().is_err());
        assert!(gui.save(&mut a).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "broken");
        fs::remove_file(&path).unwrap();
        fs::remove_file(path.with_extension("lock")).unwrap();
        fs::remove_file(path.with_extension("preview")).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
