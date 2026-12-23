//! OOS Audio display records. Samples stay in the local history buffer.
use std::time::Instant;

use super::View;
use crate::analyzer::fft;

const BANDS: usize = 96;
const HEADER: usize = 28 + BANDS;
const COLUMNS: usize = 320;
const PHASE: usize = 88 * 88 / 8;
const MAX_PACKET: usize = HEADER + COLUMNS * 4;

fn level(amplitude: f32) -> u8 {
    (200.0 + 40.0 * amplitude.max(1e-5).log10()).round().clamp(0.0, 200.0) as u8
}

pub(super) struct Analysis {
    rate: usize,
    channels: usize,
    ring: Vec<[f32; 2]>,
    cursor: usize,
    valid: usize,
    peaks: [f32; 2],
    range: f32,
    last_trace: Instant,
    window: Vec<f32>,
    real: Vec<f32>,
    imaginary: Vec<f32>,
    powers: Vec<f32>,
    bands: Vec<(usize, usize)>,
    packet: [u8; MAX_PACKET],
}

impl Analysis {
    pub fn new(rate: u32, channels: usize) -> Self {
        let rate = rate as usize;
        let size = 1 << (rate / 10).ilog2().clamp(11, 16);
        // Keep enough signal for a full 200 ms sweep and a 25 ms trigger search.
        let capacity = (rate / 4).max(size).next_power_of_two();
        let hz = rate as f64 / size as f64;
        let first = (20.0 / hz).ceil() as usize;
        let end = (size / 2 - 1).min((20000.0 / hz) as usize);
        let edge = |i| 20.0 * 1000_f64.powf(i as f64 / BANDS as f64) / hz;
        let mut bands = Vec::with_capacity(BANDS);
        for i in 0..BANDS {
            let (a, b) = (edge(i), edge(i + 1));
            if a > end as f64 {
                break;
            }
            let low = (a.ceil() as usize).clamp(first, end);
            let high = (b.ceil() as usize - 1).min(end);
            bands.push(if high < low {
                let nearest = (((a + b) * 0.5).round() as usize).clamp(first, end);
                (nearest, nearest)
            } else {
                (low, high)
            });
        }
        Self {
            rate,
            channels,
            cursor: 0,
            valid: 0,
            range: 0.0,
            last_trace: Instant::now(),
            peaks: [0.0; 2],
            ring: vec![[0.0; 2]; capacity],
            window: (0..size)
                .map(|k| 0.5 - 0.5 * (std::f32::consts::TAU * k as f32 / size as f32).cos())
                .collect(),
            real: vec![0.0; size],
            imaginary: vec![0.0; size],
            powers: vec![0.0; end + 2],
            bands,
            packet: [0; MAX_PACKET],
        }
    }

    pub fn clear(&mut self) {
        if self.valid != 0 {
            self.ring.fill([0.0; 2]);
            self.valid = 0;
            self.peaks = [0.0; 2];
            self.range = 0.0;
        }
    }

    pub fn push(&mut self, audio: &[f32]) {
        let clean = |x: f32| if x.is_finite() { x.clamp(-8.0, 8.0) } else { 0.0 };
        let mut frames = audio.chunks_exact(self.channels);
        self.valid = (self.valid + frames.len()).min(self.ring.len());
        for frame in &mut frames {
            let l = clean(frame[0]);
            let r = frame.get(1).copied().map(clean).unwrap_or(l);
            self.ring[self.cursor] = [l, r];
            self.cursor = (self.cursor + 1) & (self.ring.len() - 1);
            self.peaks[0] = self.peaks[0].max(l.abs());
            self.peaks[1] = self.peaks[1].max(r.abs());
        }
    }

    pub fn encode(&mut self, seq: u32, view: View) -> &[u8] {
        self.packet[12..HEADER].fill(0);
        let (magic, len) = match view {
            View::Levels => (b"OAS1", HEADER),
            View::Phase => {
                self.packet[HEADER..HEADER + PHASE].fill(0);
                (b"OAS2", HEADER + PHASE)
            }
            View::Sweep { us, falling, legacy, .. } => {
                self.packet[HEADER..].fill(127);
                self.packet[25] = u8::from(if legacy { us == 5000 } else { falling });
                if legacy {
                    (b"OAS3", MAX_PACKET)
                } else {
                    self.packet[26..28].copy_from_slice(&us.to_le_bytes());
                    (b"OAS4", MAX_PACKET)
                }
            }
        };
        let p = &mut self.packet;
        p[..4].copy_from_slice(magic);
        p[4..8].copy_from_slice(&seq.to_le_bytes());
        p[8..12].copy_from_slice(&(self.rate as u32).to_le_bytes());
        p[24] = self.channels as u8;
        let count = self.valid.min(self.rate * 3 / 100);
        if count == 0 {
            return &self.packet[..len];
        }
        let mask = self.ring.len() - 1;
        let start = self.cursor + self.ring.len() - count;
        let (mut ll, mut rr, mut lr) = (0_f64, 0_f64, 0_f64);
        for i in 0..count {
            let [l, r] = self.ring[(start + i) & mask];
            ll += (l * l) as f64;
            rr += (r * r) as f64;
            lr += (l * r) as f64;
            self.peaks[0] = self.peaks[0].max(l.abs());
            self.peaks[1] = self.peaks[1].max(r.abs());
        }
        let corr = if ll * rr > 1e-16 {
            (lr / (ll * rr).sqrt()).clamp(-1.0, 1.0) as f32
        } else {
            0.0
        };
        p[16..20].copy_from_slice(&corr.to_le_bytes());
        let [left, right] = std::mem::take(&mut self.peaks);
        p[20] = level(left);
        p[21] = level(right);
        p[22] = level((ll / count as f64).sqrt() as f32);
        p[23] = level((rr / count as f64).sqrt() as f32);
        let active = p[20] != 0 || p[21] != 0;
        match view {
            View::Phase if active => {
                let scale = 21.4 / left.max(right).max(0.01);
                for i in 0..count {
                    let [l, r] = self.ring[(start + i) & mask];
                    let x = ((44.0 + (r - l) * scale) as usize).min(87);
                    let y = ((44.0 - (l + r) * scale) as usize).min(87);
                    p[HEADER + 11 * y + x / 8] |= 1 << (x % 8);
                }
            }
            View::Sweep {
                us, threshold, falling, ..
            } => self.sweep(us, threshold, falling, usize::from(left < right * 0.125)),
            _ => {}
        }
        if active {
            self.spectrum();
        }
        &self.packet[..len]
    }

    fn spectrum(&mut self) {
        let size = self.window.len();
        let start = self.cursor + self.ring.len() - size;
        for i in 0..size {
            let [l, r] = self.ring[(start + i) & (self.ring.len() - 1)];
            self.real[i] = l * self.window[i];
            self.imaginary[i] = r * self.window[i];
        }
        // Pack left and right into one complex transform. Separate the real
        // spectra using the conjugate mirror, so opposite phases never cancel.
        fft(&mut self.real, &mut self.imaginary);
        let bin = self.rate as f32 / size as f32;
        let first = (20.0 / bin).ceil() as usize;
        let end = self.powers.len() - 2;
        let mut peak = first;
        let norm = (2.0 / size as f32).powi(2);
        for k in 0..=end + 1 {
            let mirror = (size - k) % size;
            let (a, b) = (self.real[k], self.imaginary[k]);
            let (c, d) = (self.real[mirror], self.imaginary[mirror]);
            let l = (a + c).powi(2) + (b - d).powi(2);
            let r = (b + d).powi(2) + (a - c).powi(2);
            self.powers[k] = l.max(r) * norm;
            if k >= first && k <= end && self.powers[k] > self.powers[peak] {
                peak = k;
            }
        }
        if self.powers[peak] > 1e-10 {
            let log = |i: usize| self.powers[i].max(1e-20).ln();
            let (l, c, r) = (log(peak - 1), log(peak), log(peak + 1));
            let offset = if c > l && c > r {
                (l - r) / (2.0 * ((l - c) + (r - c)))
            } else {
                0.0
            };
            let hz = ((peak as f32 + offset) * bin).clamp(20.0, 20000.0_f32.min(self.rate as f32 / 2.0));
            self.packet[12..16].copy_from_slice(&hz.to_le_bytes());
        }
        for (i, &(lo, hi)) in self.bands.iter().enumerate() {
            let power = self.powers[lo..=hi].iter().copied().fold(0.0, f32::max);
            self.packet[28 + i] = level(power.sqrt());
        }
    }

    fn sweep(&mut self, us: u16, threshold: i8, falling: bool, channel: usize) {
        let n = (self.rate as f64 * us as f64 / 100_000.0).round_ties_even() as usize;
        if self.valid < n {
            return;
        }
        let mask = self.ring.len() - 1;
        let mut start = self.cursor + self.ring.len() - n;
        let sign = if falling { -1.0 } else { 1.0 };
        let trigger = threshold as f32 * 0.01 * self.range.max(0.01);
        let mut best = 0.0;
        let mut delay = 0;
        for back in 0..=(self.valid - n).min(self.rate / 40) {
            let at = start + n / 5 - back;
            let a = (self.ring[(at - 1) & mask][channel] - trigger) * sign;
            let b = (self.ring[at & mask][channel] - trigger) * sign;
            if a <= 0.0 && b > 0.0 && b - a > best {
                delay = back;
                best = b - a;
            }
        }
        if best > 0.0 {
            self.packet[25] |= if channel == 0 { 2 } else { 4 };
        }
        start -= delay;
        let sample = |i| self.ring[(start + i) & mask];
        let now = Instant::now();
        let decay = (-now.duration_since(self.last_trace).as_secs_f32()).exp();
        self.last_trace = now;
        self.range = (0..n).fold((self.range * decay).max(0.01), |acc, i| {
            let [l, r] = sample(i);
            acc.max(l.abs()).max(r.abs())
        });
        let y = |v: f32| (127.0 + v * (116.0 / self.range)).round_ties_even().clamp(0.0, 254.0) as u8;
        for (x, col) in self.packet[HEADER..].as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let first = n * x / COLUMNS;
            if n < COLUMNS {
                let t = (n * x % COLUMNS) as f32 / COLUMNS as f32;
                let [l, r] = sample(first);
                let [next_l, next_r] = sample((first + 1).min(n - 1));
                col[..2].fill(y(l + (next_l - l) * t));
                col[2..].fill(y(r + (next_r - r) * t));
            } else {
                let [l, r] = sample(first);
                let (mut lo, mut hi, mut ro, mut rh) = (l, l, r, r);
                for i in first + 1..(x + 1) * n / COLUMNS {
                    let [l, r] = sample(i);
                    lo = lo.min(l);
                    hi = hi.max(l);
                    ro = ro.min(r);
                    rh = rh.max(r);
                }
                col.copy_from_slice(&[y(lo), y(hi), y(ro), y(rh)]);
            }
        }
    }
}
