//! Live spectrum of whatever is playing (WASAPI loopback on the default
//! output) or of a microphone. Capture runs on its own thread; the UI pulls a
//! spectrum per frame.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[cfg(windows)]
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, IAudioCaptureClient, IAudioClient,
    IMMDeviceEnumerator, MMDeviceEnumerator, eConsole, eRender,
};
#[cfg(windows)]
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
#[cfg(windows)]
use windows::core::HSTRING;

#[cfg(windows)]
use crate::wasapi::Format;

const N: usize = 4096;

/// What the analyzer listens to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// Whatever is playing on the default output.
    Output,
    /// A microphone, by endpoint GUID. Shared-mode capture comes after the
    /// endpoint's effects, so this is the microphone with its EQ applied.
    Mic(String),
}

struct Ring {
    buf: Vec<f32>,
    pos: usize,
    rate: u32,
    last: Instant,
}

pub struct Analyzer {
    source: Source,
    ring: Arc<Mutex<Ring>>,
    stop: Arc<AtomicBool>,
    window: Vec<f32>,
    re: Vec<f32>,
    im: Vec<f32>,
}

impl Analyzer {
    pub fn start(source: Source) -> Analyzer {
        let analyzer = Self::new(source);
        let (r, s, src) = (analyzer.ring.clone(), analyzer.stop.clone(), analyzer.source.clone());
        std::thread::Builder::new()
            .name("analyzer".into())
            .spawn(move || capture_loop(src, r, s))
            .ok();
        analyzer
    }

    fn new(source: Source) -> Self {
        let ring = Arc::new(Mutex::new(Ring {
            buf: vec![0.0; N],
            pos: 0,
            rate: 48_000,
            last: Instant::now(),
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let window = (0..N)
            .map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / N as f32).cos())
            .collect();
        Analyzer {
            source,
            ring,
            stop,
            window,
            re: vec![0.0; N],
            im: vec![0.0; N],
        }
    }

    pub fn source(&self) -> &Source {
        &self.source
    }

    /// Level in dB at each frequency (pink-tilted +3 dB/oct around 1 kHz so
    /// music looks level), or `None` when nothing has played for a moment.
    pub fn spectrum(&mut self, freqs: &[f32]) -> Option<Vec<f32>> {
        let rate = {
            let ring = self.ring.lock().ok()?;
            if ring.last.elapsed() > Duration::from_millis(400) {
                return None;
            }
            for i in 0..N {
                self.re[i] = ring.buf[(ring.pos + i) % N] * self.window[i];
            }
            ring.rate as f32
        };
        self.im.iter_mut().for_each(|v| *v = 0.0);
        fft(&mut self.re, &mut self.im);
        let norm = 2.0 / (N as f32 * 0.5);
        let bin_hz = rate / N as f32;
        let mag = |k: usize| (self.re[k] * self.re[k] + self.im[k] * self.im[k]).sqrt() * norm;
        let mut out = Vec::with_capacity(freqs.len());
        for (i, &f) in freqs.iter().enumerate() {
            // The graph extends to 20 kHz even for voice-rate microphones.
            // Keep the graph's indexing, but never extrapolate past Nyquist.
            if !f.is_finite() || f <= 0.0 || f >= rate * 0.5 {
                out.push(-120.0);
                continue;
            }
            // Each display point covers half-way to its neighbours.
            let lo = if i == 0 { f } else { (f * freqs[i - 1]).sqrt() };
            let hi = if i + 1 == freqs.len() { f } else { (f * freqs[i + 1]).sqrt() };
            let (k0, k1) = (
                ((lo / bin_hz).floor() as usize).max(1),
                ((hi / bin_hz).ceil() as usize).min(N / 2 - 1),
            );
            let m = if k1 <= k0 {
                // Below bin resolution: interpolate.
                let x = f / bin_hz;
                let k = (x.floor() as usize).clamp(1, N / 2 - 2);
                let t = (x - k as f32).clamp(0.0, 1.0);
                mag(k) * (1.0 - t) + mag(k + 1) * t
            } else {
                (k0..=k1).map(mag).fold(0.0, f32::max)
            };
            out.push(20.0 * m.max(1e-9).log10() + 3.0 * (f / 1000.0).log2());
        }
        Some(out)
    }
}

impl Drop for Analyzer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(windows)]
fn capture_loop(source: Source, ring: Arc<Mutex<Ring>>, stop: Arc<AtomicBool>) {
    crate::sys::com_init();
    while !stop.load(Ordering::Relaxed) {
        // Re-opens on default device changes and after errors (device unplugged...).
        let _ = unsafe { capture_session(&source, &ring, &stop) };
        std::thread::sleep(Duration::from_millis(500));
    }
}

#[cfg(windows)]
unsafe fn capture_session(source: &Source, ring: &Mutex<Ring>, stop: &AtomicBool) -> windows::core::Result<()> {
    unsafe {
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let (dev, flags) = match source {
            Source::Output => (en.GetDefaultAudioEndpoint(eRender, eConsole)?, AUDCLNT_STREAMFLAGS_LOOPBACK),
            Source::Mic(guid) => (en.GetDevice(&HSTRING::from(crate::sys::endpoint_id(guid, true)))?, 0),
        };
        let dev_id = crate::sys::device_id(&dev)?;
        let client: IAudioClient = dev.Activate(CLSCTX_ALL, None)?;
        let fmt = client.GetMixFormat()?;
        let format = Format::read(fmt);
        let (channels, rate) = (format.channels, format.rate);
        let init = client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 1_000_000, 0, fmt, None);
        CoTaskMemFree(Some(fmt as _));
        init?;
        let cap: IAudioCaptureClient = client.GetService()?;
        client.Start()?;
        if let Ok(mut r) = ring.lock() {
            r.rate = rate;
        }
        let mut last_check = Instant::now();
        let mut mono = Vec::new();
        let mut all = Vec::new();
        while !stop.load(Ordering::Relaxed) {
            let mut n = cap.GetNextPacketSize()?;
            while n > 0 {
                let mut data = std::ptr::null_mut();
                let mut frames = 0u32;
                let mut flags = 0u32;
                cap.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                mono.clear();
                let fr = frames as usize;
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() || channels == 0 {
                    mono.resize(fr, 0.0);
                } else {
                    all.clear();
                    format.floats(data, fr, &mut all);
                    mono.extend(all.chunks_exact(channels).map(|c| c.iter().sum::<f32>() / channels as f32));
                }
                cap.ReleaseBuffer(frames)?;
                if let Ok(mut r) = ring.lock() {
                    for &v in &mono {
                        let p = r.pos;
                        r.buf[p] = v;
                        r.pos = (p + 1) % N;
                    }
                    if !mono.is_empty() {
                        r.last = Instant::now();
                    }
                }
                n = cap.GetNextPacketSize()?;
            }
            if *source == Source::Output && last_check.elapsed() > Duration::from_secs(1) {
                last_check = Instant::now();
                let now = en
                    .GetDefaultAudioEndpoint(eRender, eConsole)
                    .and_then(|d| crate::sys::device_id(&d));
                if now.ok().as_deref() != Some(dev_id.as_str()) {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(8));
        }
        let _ = client.Stop();
        Ok(())
    }
}

/// Linux: read the default sink's monitor (what is playing, after Easy Effects)
/// through `parec`, which works on both PipeWire and PulseAudio.
#[cfg(not(windows))]
fn capture_loop(source: Source, ring: Arc<Mutex<Ring>>, stop: Arc<AtomicBool>) {
    use std::io::Read;
    use std::process::{Command, Stdio};
    const RATE: u32 = 48_000;
    while !stop.load(Ordering::Relaxed) {
        let device = match &source {
            Source::Output => "@DEFAULT_MONITOR@".to_string(),
            Source::Mic(id) => id.clone(),
        };
        let child = Command::new("parec")
            .args(["--format=float32le", "--channels=1", "--rate=48000", "--latency-msec=20", "-d", &device])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        if let Ok(mut child) = child {
            if let Ok(mut r) = ring.lock() {
                r.rate = RATE;
            }
            if let Some(mut out) = child.stdout.take() {
                let mut buf = [0u8; 4096];
                let mut carry: Vec<u8> = Vec::new();
                // `@DEFAULT_MONITOR@` is resolved once, so restart when the default output changes.
                let sink = crate::sys::default_output();
                let mut checked = Instant::now();
                while !stop.load(Ordering::Relaxed) {
                    if matches!(source, Source::Output) && checked.elapsed() > Duration::from_secs(2) {
                        checked = Instant::now();
                        if crate::sys::default_output() != sink {
                            break;
                        }
                    }
                    let Ok(n) = out.read(&mut buf) else { break };
                    if n == 0 {
                        break;
                    }
                    carry.extend_from_slice(&buf[..n]);
                    let whole = carry.len() / 4 * 4;
                    if let Ok(mut r) = ring.lock() {
                        for c in carry[..whole].as_chunks::<4>().0 {
                            let v = f32::from_le_bytes(*c);
                            let p = r.pos;
                            r.buf[p] = v;
                            r.pos = (p + 1) % N;
                        }
                        r.last = Instant::now();
                    }
                    carry.drain(..whole);
                }
            }
            let _ = child.kill();
            let _ = child.wait();
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// In-place iterative radix-2 FFT.
pub(crate) fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -2.0 * std::f32::consts::PI / len as f32;
        let (ws, wc) = ang.sin_cos();
        for start in (0..n).step_by(len) {
            let (mut cr, mut ci) = (1.0f32, 0.0f32);
            for k in 0..len / 2 {
                let (a, b) = (start + k, start + k + len / 2);
                let tr = re[b] * cr - im[b] * ci;
                let ti = re[b] * ci + im[b] * cr;
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
                let ncr = cr * wc - ci * ws;
                ci = cr * ws + ci * wc;
                cr = ncr;
            }
        }
        len <<= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::{Analyzer, N, Source};

    #[test]
    fn spectrum_hides_frequencies_outside_the_capture_band() {
        for rate in [8_000, 16_000, 32_000, 48_000, 96_000] {
            // Supply a local 1 kHz tone and energy in the last positive FFT bin.
            let mut analyzer = Analyzer::new(Source::Output);
            {
                let mut ring = analyzer.ring.lock().unwrap();
                ring.rate = rate;
                for (i, sample) in ring.buf.iter_mut().enumerate() {
                    let phase = std::f64::consts::TAU * i as f64;
                    let tone = (phase * 1000.0 / rate as f64).sin();
                    let edge = (phase * (N / 2 - 1) as f64 / N as f64).sin();
                    *sample = (0.5 * (tone + edge)) as f32;
                }
                ring.last = std::time::Instant::now();
            }
            let freqs = [1000.0, 4000.0, 8000.0, 16_000.0, 20_000.0];
            let levels = analyzer.spectrum(&freqs).unwrap();
            assert_eq!(levels.len(), freqs.len());
            assert!((-8.0..-5.0).contains(&levels[0]), "rate {rate}: {levels:?}");
            for (f, db) in freqs.into_iter().zip(levels) {
                assert!(db.is_finite());
                if f >= rate as f32 * 0.5 {
                    assert_eq!(db, -120.0, "rate {rate}, frequency {f}");
                }
            }
        }
    }

    #[test]
    fn fft_finds_sine() {
        let n = 1024;
        let mut re: Vec<f32> = (0..n)
            .map(|i| (2.0 * std::f32::consts::PI * 64.0 * i as f32 / n as f32).sin())
            .collect();
        let mut im = vec![0.0; n];
        super::fft(&mut re, &mut im);
        let mags: Vec<f32> = (0..n / 2).map(|k| (re[k] * re[k] + im[k] * im[k]).sqrt()).collect();
        let peak = mags.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).unwrap().0;
        assert_eq!(peak, 64);
    }
}
