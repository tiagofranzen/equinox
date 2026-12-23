//! OOS audio display for a paired Rigol. Only the single tray process owns the sender.
// Streaming is Windows-only for now. The settings stay shared so state.json is the same everywhere.
#![cfg_attr(not(windows), allow(dead_code))]

#[cfg(windows)]
mod capture;
#[cfg_attr(not(windows), path = "scope/control_linux.rs")]
mod control;
mod frame;
#[cfg(test)]
mod tests;

use std::io;
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

pub use control::Control;
use serde::{Deserialize, Serialize};

const PING: Duration = Duration::from_millis(500);
const EXPIRE: Duration = Duration::from_millis(1600);
const VIEW_TTL: Duration = Duration::from_millis(1100);

/// Independent of EQ mode and of the tab open in the editor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    #[default]
    Output,
    Input,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Self::Output => "Output",
            Self::Input => "Input",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Route {
    address: Ipv4Addr,
    source: Source,
}

#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub address: Option<Ipv4Addr>,
    pub enabled: bool,
    pub source: Source,
}

impl Settings {
    fn local(ip: &Ipv4Addr) -> bool {
        ip.is_private() || ip.is_link_local() || ip.is_loopback()
    }

    pub fn parse(text: &str) -> Result<Ipv4Addr, &'static str> {
        text.trim()
            .parse::<Ipv4Addr>()
            .ok()
            .filter(Self::local)
            .ok_or("Enter the scope's local IPv4 address")
    }

    fn destination(&self) -> Option<Route> {
        let address = self.address.filter(|ip| self.enabled && Self::local(ip))?;
        Some(Route {
            address,
            source: self.source,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum View {
    Levels,
    Phase,
    Sweep {
        us: u16,
        threshold: i8,
        falling: bool,
        legacy: bool,
    },
}

impl View {
    fn request(msg: &[u8]) -> Option<Self> {
        match msg {
            b"OAS1FLAT" => Some(Self::Levels),
            b"OAS2PLOT" => Some(Self::Phase),
            b"OAS3FAST" | b"OAS3SLOW" => Some(Self::Sweep {
                us: if msg == b"OAS3FAST" { 2000 } else { 5000 },
                threshold: 0,
                falling: false,
                legacy: true,
            }),
            [b'O', b'A', b'S', b'4', lo, hi, level, slope] => {
                let us = u16::from_le_bytes([*lo, *hi]);
                let threshold = *level as i8;
                if !(100..=20000).contains(&us) || !(-90..=90).contains(&threshold) || *slope > 1 {
                    return None;
                }
                Some(Self::Sweep {
                    us,
                    threshold,
                    falling: *slope == 1,
                    legacy: false,
                })
            }
            _ => None,
        }
    }
}

#[derive(Default)]
struct Link {
    ack: Option<Instant>,
    request: Option<(View, Instant)>,
}

impl Link {
    fn receive(&mut self, data: &[u8], now: Instant) {
        if data == b"OAS1PONG" {
            self.ack = Some(now);
        } else if let Some(view) = View::request(data) {
            self.request = Some((view, now));
        }
    }

    fn active(&self, now: Instant) -> Option<View> {
        self.ack.filter(|t| now.duration_since(*t) < EXPIRE)?;
        Some(
            self.request
                .filter(|(_, t)| now.duration_since(*t) < VIEW_TTL)
                .map_or(View::Levels, |(v, _)| v),
        )
    }
}

struct Worker {
    route: Route,
    quit: mpsc::Sender<()>,
    status: Arc<Mutex<&'static str>>,
}

impl Worker {
    #[cfg(not(windows))]
    fn start(_route: Route) -> io::Result<Self> {
        Err(io::ErrorKind::Unsupported.into())
    }

    #[cfg(windows)]
    fn start(route: Route) -> io::Result<Self> {
        let (quit, stop) = mpsc::channel();
        let status = Arc::new(Mutex::new("Starting"));
        let shared = status.clone();
        std::thread::Builder::new().name("rigol-audio".into()).spawn(move || {
            use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
            let report = |s| {
                if let Ok(mut state) = shared.lock() {
                    *state = s;
                }
            };
            let Ok(control) = Control::open() else {
                report("Paused · control unavailable");
                return;
            };
            let initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
            loop {
                report("Waiting for Audio");
                if stream(route, &stop, &control, &report).is_ok() {
                    break;
                }
                report("Reconnecting");
                if !matches!(stop.recv_timeout(PING), Err(mpsc::RecvTimeoutError::Timeout)) {
                    break;
                }
            }
            if initialized {
                unsafe {
                    CoUninitialize();
                }
            }
        })?;
        Ok(Self { route, quit, status })
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.quit.send(());
    }
}

/// Updated once per tray tick. No audio or socket work on the menu thread.
#[derive(Default)]
pub struct Sender(Option<Worker>);

impl Sender {
    pub fn sync(&mut self, settings: &Settings) -> &'static str {
        self.sync_with(settings, Worker::start)
    }

    fn sync_with(&mut self, settings: &Settings, start: impl FnOnce(Route) -> io::Result<Worker>) -> &'static str {
        let target = settings.destination();
        // Switching sources also drops the old WASAPI session, handshake
        // and analysis history, even if the scope's IP stays the same.
        if self.0.as_ref().map(|w| w.route) != target {
            self.0 = None;
            if let Some(route) = target {
                let Ok(worker) = start(route) else { return "Could not start" };
                self.0 = Some(worker);
            }
        }
        self.0.as_ref().and_then(|w| w.status.lock().ok().map(|s| *s)).unwrap_or("Off")
    }
}

#[cfg(windows)]
fn stream(route: Route, stop: &mpsc::Receiver<()>, control: &Control, report: &impl Fn(&'static str)) -> io::Result<()> {
    use capture::Capture;
    use std::io::ErrorKind;
    use std::net::UdpSocket;
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    socket.connect((route.address, 8779))?;
    socket.set_nonblocking(true)?;
    let mut link = Link::default();
    let mut ping_at = Instant::now();
    let mut next_frame = ping_at;
    let mut seq = 0u32;
    let mut capture = None;
    let mut buf = [0; 128];
    while matches!(stop.try_recv(), Err(mpsc::TryRecvError::Empty)) {
        let now = Instant::now();
        if now >= ping_at {
            if !control.send(stop, || socket.send(b"OAS1PING"))? {
                break;
            }
            ping_at = now + PING;
        }
        for _ in 0..16 {
            match socket.recv(&mut buf) {
                Ok(n) => link.receive(&buf[..n], now),
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == ErrorKind::ConnectionReset => {
                    link = Link::default();
                    break;
                }
                Err(e) => return Err(e),
            }
        }
        let Some(view) = link.active(now) else {
            capture = None;
            report("Waiting for Audio");
            // No acknowledged receiver. Release WASAPI and wait for a reply or the next ping.
            if !matches!(stop.recv_timeout(Duration::from_millis(75)), Err(mpsc::RecvTimeoutError::Timeout)) {
                break;
            }
            continue;
        };
        if capture.is_none() {
            match Capture::open(route.source) {
                Ok(session) => capture = Some(session),
                Err(error) => {
                    let denied = error
                        .downcast_ref::<windows::core::Error>()
                        .is_some_and(|e| e.code() == windows::Win32::Foundation::E_ACCESSDENIED);
                    report(match route.source {
                        Source::Input if denied => "Microphone access denied",
                        Source::Input => "Waiting for Windows input",
                        Source::Output => "Waiting for Windows output",
                    });
                    if !matches!(stop.recv_timeout(PING), Err(mpsc::RecvTimeoutError::Timeout)) {
                        break;
                    }
                    continue;
                }
            }
        }
        let Some(session) = capture.as_mut() else { continue };
        let Ok(fresh) = session.read() else {
            capture = None;
            report(match route.source {
                Source::Input => "Reopening Windows input",
                Source::Output => "Reopening Windows output",
            });
            if !matches!(stop.recv_timeout(Duration::from_millis(150)), Err(mpsc::RecvTimeoutError::Timeout)) {
                break;
            }
            continue;
        };
        let now = Instant::now();
        if now < next_frame || link.active(now).is_none() {
            continue;
        }
        next_frame = now + Duration::from_millis(if fresh { 6 } else { 20 });
        let packet = session.analysis.encode(seq, view);
        // A pause or source change may have arrived during the blocking read.
        if !control.send(stop, || socket.send(packet))? {
            break;
        }
        seq = seq.wrapping_add(1);
        report(if packet[20] == 0 && packet[21] == 0 {
            "Connected · Silent"
        } else {
            "Live"
        });
    }
    Ok(())
}
