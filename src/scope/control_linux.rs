//! Rigol Audio needs the Windows tray agent, so there is nothing to control on Linux.
use std::io;

pub struct Control;

impl Control {
    pub fn open() -> io::Result<Self> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "Rigol Audio is not available on Linux"))
    }

    pub fn paused(&self) -> bool {
        false
    }

    pub fn change<T>(&self, _save: impl FnOnce(bool) -> io::Result<T>) -> io::Result<T> {
        Err(io::ErrorKind::Unsupported.into())
    }
}
