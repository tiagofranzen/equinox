//! Running helper programs (pactl, flatpak, ...) without ever hanging on them.

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Default patience for quick queries.
pub const QUICK: Duration = Duration::from_secs(3);

/// Run `cmd` and return its stdout if it exits successfully within `limit`.
/// A program that takes longer is killed. stdin and stderr are discarded.
pub fn output(cmd: &mut Command, limit: Duration) -> Option<Vec<u8>> {
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    // Read on a thread so a large output can't fill the pipe and stall the child.
    let mut pipe = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut v = Vec::new();
        let _ = pipe.read_to_end(&mut v);
        v
    });
    let start = Instant::now();
    let ok = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if start.elapsed() < limit => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    // After a kill the reader is left to finish alone: a grandchild could still hold the pipe.
    if ok { reader.join().ok() } else { None }
}

/// Like [`output`], as text.
pub fn text(cmd: &mut Command, limit: Duration) -> Option<String> {
    output(cmd, limit).map(|b| String::from_utf8_lossy(&b).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn returns_output_and_kills_slow_programs() {
        let out = text(Command::new("echo").arg("hi"), QUICK);
        assert_eq!(out.as_deref().map(str::trim), Some("hi"));
        let t = Instant::now();
        assert!(output(Command::new("sleep").arg("5"), Duration::from_millis(100)).is_none());
        assert!(t.elapsed() < Duration::from_secs(2));
        assert!(output(&mut Command::new("false"), QUICK).is_none());
    }
}
