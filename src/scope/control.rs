//! A failed save must not leave the tray transmitting the last saved route.
//! The editor, CLI and tray share these handles for one Equinox data folder.
use std::{fs, io, path::PathBuf, sync::mpsc};

use windows::Win32::Foundation::{HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::System::Threading::{CreateEventW, CreateMutexW, ReleaseMutex, ResetEvent, SetEvent, WaitForSingleObject};
use windows::core::{HSTRING, Owned};

use super::Sender;

pub struct Control {
    gate: Owned<HANDLE>,
    invalidate: Owned<HANDLE>,
    paused: Owned<HANDLE>,
    marker: PathBuf,
}

// Keep acquisition and release on the same thread, including on early return.
struct Guard<'a>(&'a HANDLE);

impl Drop for Guard<'_> {
    fn drop(&mut self) {
        unsafe {
            let _ = ReleaseMutex(*self.0);
        }
    }
}

impl Control {
    pub fn open() -> io::Result<Self> {
        Self::named(
            &crate::sys::scoped(r"Local\equinox-rigol"),
            crate::paths::dir().join("rigol.paused"),
        )
    }

    fn named(name: &str, marker: PathBuf) -> io::Result<Self> {
        // Manual reset: the last packet of a blocked WASAPI read also sees the stop.
        unsafe {
            Ok(Self {
                gate: Owned::new(CreateMutexW(None, false, &HSTRING::from(name))?),
                invalidate: Owned::new(CreateEventW(None, true, false, &HSTRING::from(format!("{name}-reload")))?),
                paused: Owned::new(CreateEventW(None, true, false, &HSTRING::from(format!("{name}-paused")))?),
                marker,
            })
        }
    }

    fn lock(&self, ms: u32) -> io::Result<Guard<'_>> {
        match unsafe { WaitForSingleObject(*self.gate, ms) } {
            WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(Guard(&self.gate)),
            WAIT_TIMEOUT => Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "Rigol settings are busy. Retry the change.",
            )),
            _ => Err(io::Error::last_os_error()),
        }
    }

    fn signalled(event: HANDLE) -> bool {
        unsafe { WaitForSingleObject(event, 0) != WAIT_TIMEOUT }
    }

    pub fn paused(&self) -> bool {
        Self::signalled(*self.paused) || self.marker.try_exists().unwrap_or(true)
    }

    pub fn needs_reload(&self) -> bool {
        Self::signalled(*self.invalidate)
    }

    /// Only an explicit route edit may remove a failed-save pause. Unrelated
    /// saves, a tray restart and an EQ undo never authorize an old microphone.
    pub fn change<T>(&self, save: impl FnOnce(bool) -> io::Result<T>) -> io::Result<T> {
        let _guard = self.lock(500)?;
        let was_paused = self.paused();
        unsafe {
            SetEvent(*self.paused)?;
            SetEvent(*self.invalidate)?;
        }
        // The event works even on a read-only/full disk. When possible, also
        // preserve the stop across process exits or a power loss.
        let marked = self.marker.try_exists().unwrap_or(false) || fs::File::create_new(&self.marker).is_ok();
        let result = save(was_paused).map_err(|e| {
            let message = if marked {
                "Rigol paused"
            } else {
                "Rigol paused for this session only. Retry before restarting"
            };
            io::Error::new(e.kind(), format!("{message}. {e}"))
        })?;
        if marked {
            fs::remove_file(&self.marker).map_err(|e| io::Error::new(e.kind(), format!("Rigol remains paused. {e}")))?;
        }
        unsafe { ResetEvent(*self.paused)? };
        Ok(result)
    }

    /// Tray only. Retire the old worker under the same lock as its final
    /// send. The caller must reload the saved state before starting another.
    pub fn retire(&self, sender: &mut Sender) -> io::Result<()> {
        let _guard = self.lock(0)?;
        *sender = Sender::default();
        unsafe { ResetEvent(*self.invalidate)? };
        Ok(())
    }

    /// No filesystem calls or blocking waits on the packet path. If a change
    /// is underway the worker can discard this frame instead of queueing it.
    pub(super) fn send(&self, stop: &mpsc::Receiver<()>, send: impl FnOnce() -> io::Result<usize>) -> io::Result<bool> {
        let Ok(_guard) = self.lock(0) else { return Ok(false) };
        if self.needs_reload() || Self::signalled(*self.paused) || !matches!(stop.try_recv(), Err(mpsc::TryRecvError::Empty)) {
            return Ok(false);
        }
        send()?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scope::{Route, Source, Worker};
    use std::sync::{Arc, Mutex};

    #[test]
    fn failed_save_blocks_in_flight_microphone_and_retires_it_before_retry() {
        let name = format!(r"Local\equinox-control-test-{}", std::process::id());
        // Simulate a read-only settings directory by using a nonexistent parent.
        let marker = std::env::temp_dir()
            .join(format!("eqx-absent-{}", std::process::id()))
            .join("rigol.paused");
        let editor = Control::named(&name, marker.clone()).unwrap();
        let tray = Control::named(&name, marker.clone()).unwrap();
        let (quit, stop) = mpsc::channel();
        let mut sender = Sender(Some(Worker {
            route: Route {
                address: [127, 0, 0, 1].into(),
                source: Source::Input,
            },
            quit,
            status: Arc::new(Mutex::new("Live")),
        }));
        let (read, ready) = mpsc::sync_channel(0);
        let (report, sent) = mpsc::sync_channel(0);
        let worker = std::thread::spawn(move || {
            let worker = Control::named(&name, marker).unwrap();
            while ready.recv().is_ok() {
                report.send(worker.send(&stop, || Ok(1)).unwrap()).unwrap();
            }
        });
        let packet = || {
            read.send(()).unwrap();
            sent.recv().unwrap()
        };
        assert!(packet());
        let result = editor.change(|paused| {
            assert!(!paused);
            assert!(!packet(), "a frame completing during the save must be discarded");
            Err::<(), _>(io::ErrorKind::PermissionDenied.into())
        });
        assert!(result.is_err());
        assert!(tray.paused() && tray.needs_reload());
        assert!(!packet());
        editor
            .change(|paused| {
                assert!(paused);
                Ok(())
            })
            .unwrap();
        assert!(!tray.paused());
        assert!(!packet(), "a successful retry cannot reactivate the old route");
        tray.retire(&mut sender).unwrap();
        assert!(!tray.needs_reload());
        assert!(!packet(), "a retired worker cannot transmit after a reload");
        drop(read);
        worker.join().unwrap();
    }
}
