//! Everything equinox persists, in one serde tree (`state.json`).
//!
//! Profiles are a shared library of sounds. A chain is what one device gets:
//! a profile, an optional measured correction, preamp and balance. The global
//! chain covers every output; in per-device mode each output can have its own.
//! Microphones always have a chain each, and their own set of profiles.

use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FilterKind {
    Peak,
    LowShelf,
    HighShelf,
    LowPass,
    HighPass,
    Notch,
    BandPass,
}

impl FilterKind {
    pub const ALL: [FilterKind; 7] = [
        FilterKind::Peak,
        FilterKind::LowShelf,
        FilterKind::HighShelf,
        FilterKind::LowPass,
        FilterKind::HighPass,
        FilterKind::Notch,
        FilterKind::BandPass,
    ];

    pub fn label(self) -> &'static str {
        match self {
            FilterKind::Peak => "Peak",
            FilterKind::LowShelf => "Low shelf",
            FilterKind::HighShelf => "High shelf",
            FilterKind::LowPass => "Low pass",
            FilterKind::HighPass => "High pass",
            FilterKind::Notch => "Notch",
            FilterKind::BandPass => "Band pass",
        }
    }

    /// Equalizer APO filter code.
    pub fn code(self) -> &'static str {
        match self {
            FilterKind::Peak => "PK",
            FilterKind::LowShelf => "LSC",
            FilterKind::HighShelf => "HSC",
            FilterKind::LowPass => "LPQ",
            FilterKind::HighPass => "HPQ",
            FilterKind::Notch => "NO",
            FilterKind::BandPass => "BP",
        }
    }

    pub fn from_name(s: &str) -> Option<FilterKind> {
        Some(match s.to_ascii_lowercase().as_str() {
            "pk" | "peq" | "peak" | "peaking" | "bell" => FilterKind::Peak,
            "ls" | "lsc" | "lowshelf" | "low-shelf" | "low_shelf" => FilterKind::LowShelf,
            "hs" | "hsc" | "highshelf" | "high-shelf" | "high_shelf" => FilterKind::HighShelf,
            "lp" | "lpq" | "lowpass" | "low-pass" | "lpf" => FilterKind::LowPass,
            "hp" | "hpq" | "highpass" | "high-pass" | "hpf" => FilterKind::HighPass,
            "no" | "notch" => FilterKind::Notch,
            "bp" | "bandpass" | "band-pass" => FilterKind::BandPass,
            _ => return None,
        })
    }

    pub fn has_gain(self) -> bool {
        matches!(self, FilterKind::Peak | FilterKind::LowShelf | FilterKind::HighShelf)
    }
}

fn yes() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Band {
    pub kind: FilterKind,
    pub freq: f32,
    #[serde(default)]
    pub gain: f32,
    pub q: f32,
    #[serde(default = "yes")]
    pub enabled: bool,
}

impl Band {
    pub fn new(kind: FilterKind, freq: f32, gain: f32, q: f32) -> Band {
        Band {
            kind,
            freq,
            gain,
            q,
            enabled: true,
        }
    }

    pub fn clamp(&mut self) {
        self.freq = self.freq.clamp(10.0, 22_000.0);
        self.gain = self.gain.clamp(-30.0, 30.0);
        self.q = self.q.clamp(0.1, 30.0);
    }
}

/// The four "simple mode" macros. Each is a fixed filter whose gain is the slider.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Tone {
    #[serde(default)]
    pub bass: f32,
    #[serde(default)]
    pub warmth: f32,
    #[serde(default)]
    pub clarity: f32,
    #[serde(default)]
    pub air: f32,
}

impl Tone {
    pub const NAMES: [&'static str; 4] = ["Bass", "Warmth", "Clarity", "Air"];
    pub const HINTS: [&'static str; 4] = ["Low shelf · 105 Hz", "Peak · 250 Hz", "Peak · 2.8 kHz", "High shelf · 10 kHz"];

    pub fn get(&self, i: usize) -> f32 {
        [self.bass, self.warmth, self.clarity, self.air][i]
    }

    pub fn get_mut(&mut self, i: usize) -> &mut f32 {
        match i {
            0 => &mut self.bass,
            1 => &mut self.warmth,
            2 => &mut self.clarity,
            _ => &mut self.air,
        }
    }

    pub fn filters(&self) -> Vec<Band> {
        let defs = [
            (FilterKind::LowShelf, 105.0, self.bass, 0.7),
            (FilterKind::Peak, 250.0, self.warmth, 0.8),
            (FilterKind::Peak, 2800.0, self.clarity, 0.9),
            (FilterKind::HighShelf, 10_000.0, self.air, 0.7),
        ];
        defs.into_iter()
            .filter(|d| d.2.abs() >= 0.05)
            .map(|(k, f, g, q)| Band::new(k, f, g, q))
            .collect()
    }

    pub fn is_flat(&self) -> bool {
        (0..4).all(|i| self.get(i).abs() < 0.05)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub id: u64,
    pub name: String,
    #[serde(default)]
    pub tone: Tone,
    #[serde(default)]
    pub bands: Vec<Band>,
    /// A microphone profile: listed for inputs instead of outputs.
    #[serde(default)]
    pub mic: bool,
    /// Belongs to one setup (or device) and is edited in place. Presets are
    /// the profiles that are not private: they are never edited, only copied
    /// from, so loading one into a setup can't change anything else.
    #[serde(default)]
    pub private: bool,
}

impl Profile {
    /// Tone macros plus enabled bands, in processing order.
    pub fn filters(&self) -> Vec<Band> {
        let mut f = self.tone.filters();
        f.extend(self.bands.iter().filter(|b| b.enabled).cloned());
        f
    }
}

/// A correction for a headphone (AutoEq) or a microphone (the mic library),
/// or an imported one. Applied before the profile.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Correction {
    pub name: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub filters: Vec<Band>,
    /// GraphicEQ points (Hz, dB) for corrections that come as a curve.
    #[serde(default)]
    pub graphic: Vec<(f32, f32)>,
}

impl Correction {
    /// The correction blended toward flat: 1.0 is the full measurement-based fix.
    pub fn scaled(&self, strength: f32) -> (Vec<Band>, Vec<(f32, f32)>) {
        let s = strength.clamp(0.0, 1.5);
        let filters = self
            .filters
            .iter()
            .filter(|b| b.enabled)
            .map(|b| {
                let mut b = b.clone();
                if b.kind.has_gain() {
                    b.gain *= s;
                }
                b
            })
            .filter(|b| !b.kind.has_gain() || b.gain.abs() >= 0.01)
            .collect();
        let graphic = if s <= 0.0 {
            Vec::new()
        } else {
            self.graphic.iter().map(|&(f, g)| (f, g * s)).collect()
        };
        (filters, graphic)
    }
}

fn one() -> f32 {
    1.0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Chain {
    pub profile: Option<u64>,
    #[serde(default)]
    pub correction: Option<Correction>,
    #[serde(default = "one")]
    pub strength: f32,
    #[serde(default = "yes")]
    pub auto_preamp: bool,
    /// Used when `auto_preamp` is off.
    #[serde(default)]
    pub preamp: f32,
    /// dB; positive pulls the image right by attenuating the left channel.
    #[serde(default)]
    pub balance: f32,
}

impl Chain {
    /// No profile, no correction: what a microphone has until it is touched.
    pub const FLAT: Chain = Chain {
        profile: None,
        correction: None,
        strength: 1.0,
        auto_preamp: true,
        preamp: 0.0,
        balance: 0.0,
    };
}

impl Default for Chain {
    fn default() -> Self {
        Chain::FLAT
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DeviceEntry {
    /// Endpoint GUID, lowercase with braces.
    pub id: String,
    /// Last seen display name, so rules and the CLI read well when unplugged.
    pub name: String,
    /// When true the device uses the global chain.
    #[serde(default = "yes")]
    pub follow_global: bool,
    #[serde(default)]
    pub chain: Chain,
    /// AutoEq suggestion the user dismissed, so it isn't offered again.
    #[serde(default)]
    pub dismissed_suggestion: Option<String>,
    /// For microphones: the saved setup this chain follows.
    #[serde(default)]
    pub active_setup: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    #[default]
    Global,
    PerDevice,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Target {
    Global,
    Device(String),
    /// A capture endpoint. Never stored in rules, so older builds can still
    /// read the state file.
    Mic(String),
}

impl Target {
    pub fn is_mic(&self) -> bool {
        matches!(self, Target::Mic(_))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Trigger {
    /// The device is the Windows default output.
    DefaultDevice { device: String },
    /// Local time window, "HH:MM"; wraps past midnight when end < start.
    TimeRange { start: String, end: String },
    /// A process with this exe name is running (case-insensitive).
    AppRunning { exe: String },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Action {
    UseSetup { target: Target, setup: u64 },
    UseProfile { target: Target, profile: u64 },
    Bypass { on: bool },
    Strength { target: Target, value: f32 },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    pub id: u64,
    pub name: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    pub trigger: Trigger,
    pub action: Action,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Keep the tray agent running (needed for rules and hotkeys).
    pub agent: bool,
    pub hotkeys: bool,
    /// Bypass keeps the preamp, so A/B compares EQ rather than loudness.
    pub level_matched_bypass: bool,
    pub analyzer: bool,
    pub band_curves: bool,
    /// Extra safety margin on top of the auto preamp, dB.
    pub headroom: f32,
    pub accent: [u8; 3],
    pub advanced: bool,
    /// First-launch setup (start with Windows) has run.
    pub setup_done: bool,
    /// "Hear yourself" playback volume, 1.0 = as loud as the microphone delivers.
    pub monitor_volume: f32,
    /// Switch a microphone to its own effects when Windows Voice Clarity is
    /// running in their place (which keeps Equalizer APO from loading).
    pub fix_enhancements: bool,
    /// Look for a newer release when the app starts.
    pub auto_update: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            agent: true,
            hotkeys: true,
            level_matched_bypass: true,
            analyzer: true,
            band_curves: true,
            headroom: 0.0,
            accent: [125, 249, 255],
            advanced: false,
            setup_done: false,
            monitor_volume: 1.0,
            fix_enhancements: true,
            auto_update: true,
        }
    }
}

/// A named, complete output sound: profile, headphone correction, strength,
/// preamp and balance. Picking one in the side bar copies it into the global
/// chain; while it is active, edits are written back to it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Setup {
    pub id: u64,
    pub name: String,
    pub chain: Chain,
    /// A microphone (input) setup rather than an output one.
    #[serde(default)]
    pub mic: bool,
}

/// File form of a [`Setup`] for import and export.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SetupFile {
    pub equinox_setup: u32,
    pub name: String,
    pub chain: Chain,
    #[serde(default)]
    pub profile: Option<Profile>,
    #[serde(default)]
    pub mic: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct State {
    #[serde(default)]
    pub mode: Mode,
    #[serde(default)]
    pub bypass: bool,
    #[serde(default)]
    pub global: Chain,
    #[serde(default)]
    pub devices: Vec<DeviceEntry>,
    /// Microphones that have been set up. Each owns its chain.
    #[serde(default)]
    pub mics: Vec<DeviceEntry>,
    /// Bypass for microphones, separate from the output bypass.
    #[serde(default)]
    pub mic_bypass: bool,
    /// The starter microphone profiles have been added (once, also for
    /// state files from before microphones existed).
    #[serde(default)]
    pub mic_presets: bool,
    #[serde(default)]
    pub profiles: Vec<Profile>,
    /// Saved whole sounds (one per headphone / speaker set).
    #[serde(default)]
    pub setups: Vec<Setup>,
    /// Every setup has been given its own private copy of its EQ.
    #[serde(default)]
    pub setups_owned: bool,
    /// The setup the global chain currently follows.
    #[serde(default)]
    pub active_setup: Option<u64>,
    #[serde(default)]
    pub rules: Vec<Rule>,
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub next_id: u64,
}

impl Default for State {
    fn default() -> Self {
        let mut s = State {
            mode: Mode::Global,
            bypass: false,
            global: Chain::default(),
            devices: Vec::new(),
            mics: Vec::new(),
            mic_bypass: false,
            mic_presets: false,
            profiles: Vec::new(),
            setups: Vec::new(),
            setups_owned: true,
            active_setup: None,
            rules: Vec::new(),
            settings: Settings::default(),
            next_id: 1,
        };
        for (name, tone, bands) in crate::presets::builtin() {
            let id = s.new_id();
            s.profiles.push(Profile {
                id,
                name: name.to_string(),
                tone,
                bands,
                mic: false,
                private: false,
            });
        }
        s.global.profile = s.profiles.first().map(|p| p.id);
        s.seed_mic_presets();
        s
    }
}

impl State {
    pub fn new_id(&mut self) -> u64 {
        let used = self
            .profiles
            .iter()
            .map(|p| p.id)
            .chain(self.rules.iter().map(|r| r.id))
            .chain(self.setups.iter().map(|x| x.id))
            .max()
            .unwrap_or(0);
        self.next_id = self.next_id.max(used + 1);
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn unique_setup_name(&self, base: &str, mic: bool) -> String {
        let base = if base.trim().is_empty() { "Setup" } else { base.trim() };
        let mut name = base.to_string();
        let mut n = 2;
        while self.setups.iter().any(|x| x.mic == mic && x.name.eq_ignore_ascii_case(&name)) {
            name = format!("{base} {n}");
            n += 1;
        }
        name
    }

    /// The setup `target` (the global output chain, an owned output device, or a microphone) follows.
    pub fn active_setup_for(&self, target: &Target) -> Option<u64> {
        match target {
            Target::Mic(id) => self.mic(id).and_then(|d| d.active_setup),
            Target::Device(id) if self.owns_chain(target) => self.device(id).and_then(|d| d.active_setup),
            _ => self.active_setup,
        }
    }

    pub fn set_active_setup(&mut self, target: &Target, id: Option<u64>) {
        // Ensure at most one target live-syncs to the same setup at a time.
        if let Some(sid) = id {
            if !target.is_mic() {
                if !matches!(target, Target::Global) && self.active_setup == Some(sid) {
                    self.active_setup = None;
                    let c = self.global.clone();
                    self.global = self.own_chain(c);
                }
                let dev_ids: Vec<String> = self
                    .devices
                    .iter()
                    .filter(|d| d.active_setup == Some(sid) && *target != Target::Device(d.id.clone()))
                    .map(|d| d.id.clone())
                    .collect();
                for did in dev_ids {
                    let c = self.device(&did).map(|d| d.chain.clone()).unwrap_or_default();
                    let owned = self.own_chain(c);
                    if let Some(d) = self.devices.iter_mut().find(|d| d.id == did) {
                        d.active_setup = None;
                        d.chain = owned;
                    }
                }
            } else {
                let mic_ids: Vec<String> = self
                    .mics
                    .iter()
                    .filter(|m| m.active_setup == Some(sid) && *target != Target::Mic(m.id.clone()))
                    .map(|m| m.id.clone())
                    .collect();
                for mid in mic_ids {
                    let c = self.mic(&mid).map(|m| m.chain.clone()).unwrap_or_default();
                    let owned = self.own_chain(c);
                    if let Some(m) = self.mics.iter_mut().find(|m| m.id == mid) {
                        m.active_setup = None;
                        m.chain = owned;
                    }
                }
            }
        }
        match target {
            Target::Mic(m) => self.mic_mut(m, "").active_setup = id,
            Target::Device(d) if self.owns_chain(target) => self.device_mut(d, "").active_setup = id,
            _ => self.active_setup = id,
        }
    }

    pub fn setup(&self, id: u64) -> Option<&Setup> {
        self.setups.iter().find(|x| x.id == id)
    }

    /// Find a setup by name (exact, then prefix, then substring; case-insensitive).
    pub fn find_setup(&self, query: &str, mic: bool) -> Option<u64> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return None;
        }
        let pool: Vec<&Setup> = self.setups.iter().filter(|x| x.mic == mic).collect();
        if let Some(x) = pool.iter().find(|x| x.name.to_lowercase() == q) {
            return Some(x.id);
        }
        if let Some(x) = pool.iter().find(|x| x.name.to_lowercase().starts_with(&q)) {
            return Some(x.id);
        }
        pool.iter().find(|x| x.name.to_lowercase().contains(&q)).map(|x| x.id)
    }

    /// Save the target's current chain as a new setup and make it the active one.
    pub fn add_setup(&mut self, target: &Target, name: &str) -> u64 {
        let id = self.new_id();
        let mic = target.is_mic();
        let name = self.unique_setup_name(name, mic);
        let chain = self.chain(target).clone();
        let chain = self.own_chain(chain);
        self.setups.push(Setup { id, name, chain, mic });
        self.apply_setup(target, id);
        id
    }

    /// Copy a saved setup, including its own copy of the profile so the two
    /// can be edited apart, and switch to the copy.
    pub fn duplicate_setup(&mut self, target: &Target, id: u64) -> Option<u64> {
        let src = self.setups.iter().find(|x| x.id == id)?.clone();
        let mut chain = src.chain;
        if let Some(p) = chain.profile.and_then(|p| self.profile(p)).cloned() {
            let pid = self.new_id();
            let name = self.unique_name(&format!("{} copy", p.name));
            self.profiles.push(Profile { id: pid, name, private: true, ..p });
            chain.profile = Some(pid);
        }
        let nid = self.new_id();
        let name = self.unique_setup_name(&format!("{} copy", src.name), src.mic);
        self.setups.push(Setup { id: nid, name, chain, mic: src.mic });
        self.apply_setup(target, nid);
        Some(nid)
    }

    /// A setup as a JSON file that carries its profile, so it works anywhere.
    pub fn export_setup(&self, id: u64) -> Option<String> {
        let x = self.setups.iter().find(|x| x.id == id)?;
        let profile = x.chain.profile.and_then(|p| self.profile(p)).cloned();
        let file = SetupFile {
            equinox_setup: 1,
            name: x.name.clone(),
            chain: x.chain.clone(),
            profile,
            mic: x.mic,
        };
        serde_json::to_string_pretty(&file).ok()
    }

    /// Add a setup from [`export_setup`](Self::export_setup) output and switch
    /// `target` to it. A file of the other kind (output vs. microphone) is
    /// rejected.
    pub fn import_setup(&mut self, target: &Target, text: &str) -> Result<u64, String> {
        let f: SetupFile = serde_json::from_str(text).map_err(|_| "that isn't an equinox setup file".to_string())?;
        let mic = target.is_mic();
        if f.mic != mic {
            return Err(if f.mic {
                "that's a microphone setup. Import it on the Input EQ page".to_string()
            } else {
                "that's an output setup. Import it on the Output EQ page".to_string()
            });
        }
        let mut chain = f.chain;
        chain.profile = None;
        if let Some(p) = f.profile {
            let pid = self.new_id();
            let name = self.unique_name(&p.name);
            self.profiles.push(Profile { id: pid, name, mic, private: true, ..p });
            chain.profile = Some(pid);
        }
        let id = self.new_id();
        let name = self.unique_setup_name(&f.name, mic);
        self.setups.push(Setup { id, name, chain, mic });
        self.apply_setup(target, id);
        Ok(id)
    }

    /// Switch `target` to a saved setup.
    pub fn apply_setup(&mut self, target: &Target, id: u64) {
        if let Some(x) = self.setups.iter().find(|x| x.id == id && x.mic == target.is_mic()) {
            let chain = x.chain.clone();
            *self.chain_mut(target) = chain;
            self.set_active_setup(target, Some(id));
        }
    }

    pub fn delete_setup(&mut self, id: u64) {
        self.setups.retain(|x| x.id != id);
        if self.active_setup == Some(id) {
            self.active_setup = None;
        }
        for d in &mut self.devices {
            if d.active_setup == Some(id) {
                d.active_setup = None;
            }
        }
        for m in &mut self.mics {
            if m.active_setup == Some(id) {
                m.active_setup = None;
            }
        }
        self.rules
            .retain(|r| !matches!(&r.action, Action::UseSetup { setup, .. } if *setup == id));
    }

    /// A copy of a profile that belongs to whoever holds the copy.
    pub fn fork_profile(&mut self, id: u64) -> Option<u64> {
        let p = self.profile(id)?.clone();
        let nid = self.new_id();
        self.profiles.push(Profile { id: nid, private: true, ..p });
        Some(nid)
    }

    /// The chain with its own private copy of any private profile, so the
    /// copy can be edited without touching the original.
    pub fn own_chain(&mut self, mut chain: Chain) -> Chain {
        if let Some(id) = chain.profile
            && self.profile(id).is_some_and(|p| p.private)
        {
            chain.profile = self.fork_profile(id);
        }
        chain
    }

    /// The profile `target` can edit: a preset is first copied into a private
    /// profile (named after it), so presets themselves never change.
    pub fn editable_profile(&mut self, target: &Target) -> u64 {
        let id = self.ensure_profile(target);
        if self.profile(id).is_some_and(|p| p.private) {
            return id;
        }
        let Some(new) = self.fork_profile(id) else { return id };
        if let Some(p) = self.profile_mut(new) {
            p.name = format!("{} (edited)", p.name);
        }
        self.chain_mut(target).profile = Some(new);
        new
    }

    /// GUI edits write straight to `profile_mut`. If that hit a preset on
    /// `target`, move the edit onto a private copy and restore the preset from
    /// `base` (the state before the edit).
    pub fn fork_edited_preset(&mut self, target: &Target, base: &State) {
        let Some(id) = self.chain(target).profile else { return };
        let (Some(cur), Some(old)) = (self.profile(id), base.profile(id)) else { return };
        if cur.private || (cur.tone == old.tone && cur.bands == old.bands) {
            return;
        }
        let Some(new) = self.fork_profile(id) else { return };
        if let Some(p) = self.profile_mut(new) {
            p.name = format!("{} (edited)", old.name);
        }
        if let Some(p) = self.profile_mut(id) {
            p.tone = old.tone;
            p.bands = old.bands.clone();
        }
        self.chain_mut(target).profile = Some(new);
    }

    /// Keep every active setup equal to the sound it is applied to (edits save
    /// themselves), make sure each output / microphone has a setup, and drop
    /// private profiles nothing uses any more.
    pub fn sync_setups(&mut self) {
        self.adopt_owned_setups();
        self.sync_target(&Target::Global, true);
        let devs: Vec<Target> = self
            .devices
            .iter()
            .filter(|d| !d.follow_global)
            .map(|d| Target::Device(d.id.clone()))
            .collect();
        for t in &devs {
            self.sync_target(t, false);
        }
        let mics: Vec<Target> = self.mics.iter().map(|m| Target::Mic(m.id.clone())).collect();
        for t in &mics {
            self.sync_target(t, true);
        }
        self.gc_private();
    }

    fn sync_target(&mut self, t: &Target, create: bool) {
        let mic = t.is_mic();
        let chain = self.chain(t).clone();
        let active = self.active_setup_for(t).filter(|id| self.setups.iter().any(|x| x.id == *id && x.mic == mic));
        match active {
            Some(id) => {
                if let Some(x) = self.setups.iter_mut().find(|x| x.id == id)
                    && x.chain != chain
                {
                    x.chain = chain;
                }
            }
            None if create => {
                let id = self.new_id();
                let name = self.unique_setup_name(if mic { "My mic" } else { "My sound" }, mic);
                self.setups.push(Setup { id, name, chain, mic });
                self.set_active_setup(t, Some(id));
            }
            None => {}
        }
    }

    /// One-time upgrade: setups used to share profiles from a common library.
    /// Give each its own private copy (the live sound wins over the saved one).
    fn adopt_owned_setups(&mut self) {
        if self.setups_owned {
            return;
        }
        self.setups_owned = true;
        let mut targets = vec![Target::Global];
        targets.extend(self.mics.iter().map(|m| Target::Mic(m.id.clone())));
        for t in &targets {
            self.sync_target(t, false);
        }
        for i in 0..self.setups.len() {
            let sid = self.setups[i].id;
            let Some(pid) = self.setups[i].chain.profile else { continue };
            if self.profile(pid).is_none_or(|p| p.private) {
                continue;
            }
            let Some(new) = self.fork_profile(pid) else { continue };
            self.setups[i].chain.profile = Some(new);
            for t in &targets {
                if self.active_setup_for(t) == Some(sid) {
                    self.chain_mut(t).profile = Some(new);
                }
            }
        }
    }

    fn gc_private(&mut self) {
        let mut used: std::collections::HashSet<u64> = std::collections::HashSet::new();
        let chains = std::iter::once(&self.global)
            .chain(self.setups.iter().map(|x| &x.chain))
            .chain(self.devices.iter().map(|d| &d.chain))
            .chain(self.mics.iter().map(|d| &d.chain));
        used.extend(chains.filter_map(|c| c.profile));
        self.profiles.retain(|p| !p.private || used.contains(&p.id));
    }

    pub fn profile(&self, id: u64) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.id == id)
    }

    pub fn profile_mut(&mut self, id: u64) -> Option<&mut Profile> {
        self.profiles.iter_mut().find(|p| p.id == id)
    }

    /// Add the starter microphone profiles if this state never had them.
    pub fn seed_mic_presets(&mut self) {
        if self.mic_presets {
            return;
        }
        self.mic_presets = true;
        for (name, tone, bands) in crate::presets::builtin_mic() {
            let id = self.new_id();
            let name = self.unique_name(name);
            self.profiles.push(Profile {
                id,
                name,
                tone,
                bands,
                mic: true,
                private: false,
            });
        }
    }

    /// Profiles for outputs (`mic == false`) or for microphones.
    pub fn profiles_for(&self, mic: bool) -> impl Iterator<Item = &Profile> {
        self.profiles.iter().filter(move |p| p.mic == mic && !p.private)
    }

    pub fn mic(&self, id: &str) -> Option<&DeviceEntry> {
        self.mics.iter().find(|d| d.id.eq_ignore_ascii_case(id))
    }

    /// The microphone's entry, created flat on first touch.
    pub fn mic_mut(&mut self, id: &str, name: &str) -> &mut DeviceEntry {
        if let Some(i) = self.mics.iter().position(|d| d.id.eq_ignore_ascii_case(id)) {
            if !name.is_empty() {
                self.mics[i].name = name.to_string();
            }
            return &mut self.mics[i];
        }
        self.mics.push(DeviceEntry {
            id: id.to_ascii_lowercase(),
            name: name.to_string(),
            follow_global: false,
            chain: Chain::FLAT,
            dismissed_suggestion: None,
            active_setup: None,
        });
        self.mics.last_mut().unwrap()
    }

    /// Whether `target` is bypassed (outputs and microphones bypass separately).
    pub fn bypassed(&self, target: &Target) -> bool {
        if target.is_mic() { self.mic_bypass } else { self.bypass }
    }

    pub fn device(&self, id: &str) -> Option<&DeviceEntry> {
        self.devices.iter().find(|d| d.id.eq_ignore_ascii_case(id))
    }

    /// The device entry, created (following global) on first touch.
    pub fn device_mut(&mut self, id: &str, name: &str) -> &mut DeviceEntry {
        if let Some(i) = self.devices.iter().position(|d| d.id.eq_ignore_ascii_case(id)) {
            if !name.is_empty() {
                self.devices[i].name = name.to_string();
            }
            return &mut self.devices[i];
        }
        let chain = self.global.clone();
        let chain = self.own_chain(chain);
        self.devices.push(DeviceEntry {
            id: id.to_ascii_lowercase(),
            name: name.to_string(),
            follow_global: true,
            chain,
            dismissed_suggestion: None,
            active_setup: None,
        });
        self.devices.last_mut().unwrap()
    }

    /// The chain actually used for a target (devices may follow global).
    pub fn chain(&self, target: &Target) -> &Chain {
        match target {
            Target::Mic(id) => self.mic(id).map(|d| &d.chain).unwrap_or(&Chain::FLAT),
            Target::Device(id) if self.mode == Mode::PerDevice => match self.device(id) {
                Some(d) if !d.follow_global => &d.chain,
                _ => &self.global,
            },
            _ => &self.global,
        }
    }

    /// Whether edits to `target` land on its own chain or on the global one.
    pub fn owns_chain(&self, target: &Target) -> bool {
        match target {
            Target::Global | Target::Mic(_) => true,
            Target::Device(id) => self.mode == Mode::PerDevice && self.device(id).is_some_and(|d| !d.follow_global),
        }
    }

    /// Mutable chain for a target; device targets that follow global edit global.
    pub fn chain_mut(&mut self, target: &Target) -> &mut Chain {
        if let Target::Mic(id) = target {
            return &mut self.mic_mut(id, "").chain;
        }
        if let Target::Device(id) = target
            && self.owns_chain(target)
            && let Some(i) = self.devices.iter().position(|d| d.id.eq_ignore_ascii_case(id))
        {
            return &mut self.devices[i].chain;
        }
        &mut self.global
    }

    /// Give a device its own chain, starting from a copy of global.
    pub fn detach_device(&mut self, id: &str, name: &str) {
        self.mode = Mode::PerDevice;
        let global = self.global.clone();
        let global = self.own_chain(global);
        let d = self.device_mut(id, name);
        if d.follow_global {
            d.follow_global = false;
            d.chain = global;
        }
    }

    /// The profile a target's chain points at, creating "Custom" if it has none.
    pub fn ensure_profile(&mut self, target: &Target) -> u64 {
        if let Some(id) = self.chain(target).profile
            && self.profile(id).is_some()
        {
            return id;
        }
        let id = self.new_id();
        let name = self.unique_name(if target.is_mic() { "My mic" } else { "Custom" });
        self.profiles.push(Profile {
            id,
            name,
            tone: Tone::default(),
            bands: Vec::new(),
            mic: target.is_mic(),
            private: true,
        });
        self.chain_mut(target).profile = Some(id);
        id
    }

    pub fn unique_name(&self, base: &str) -> String {
        if !self.profiles.iter().any(|p| p.name.eq_ignore_ascii_case(base)) {
            return base.to_string();
        }
        (2..)
            .map(|n| format!("{base} {n}"))
            .find(|n| !self.profiles.iter().any(|p| p.name.eq_ignore_ascii_case(n)))
            .unwrap()
    }

    pub fn delete_profile(&mut self, id: u64) {
        self.profiles.retain(|p| p.id != id);
        let clear = |c: &mut Chain| {
            if c.profile == Some(id) {
                c.profile = None;
            }
        };
        clear(&mut self.global);
        for x in &mut self.setups {
            clear(&mut x.chain);
        }
        for d in self.devices.iter_mut().chain(&mut self.mics) {
            clear(&mut d.chain);
        }
        self.rules
            .retain(|r| !matches!(&r.action, Action::UseProfile { profile, .. } if *profile == id));
    }

    /// Case-insensitive lookup by id, exact name, then unique prefix/substring.
    pub fn find_profile(&self, query: &str) -> Option<u64> {
        self.find_profile_in(query, None)
    }

    /// [`find_profile`](Self::find_profile), trying output (`Some(false)`) or
    /// microphone (`Some(true)`) profiles first when a name fits both kinds.
    pub fn find_profile_in(&self, query: &str, mic: Option<bool>) -> Option<u64> {
        let q = query.trim().to_lowercase();
        if let Ok(id) = q.parse::<u64>()
            && self.profile(id).is_some()
        {
            return Some(id);
        }
        let kinds: &[Option<bool>] = if mic.is_some() { &[mic, None] } else { &[None] };
        for kind in kinds {
            let pool: Vec<&Profile> = self.profiles.iter().filter(|p| !p.private && kind.is_none_or(|m| p.mic == m)).collect();
            if let Some(p) = pool.iter().find(|p| p.name.to_lowercase() == q) {
                return Some(p.id);
            }
            for pred in [
                &(|n: &str| n.starts_with(&q)) as &dyn Fn(&str) -> bool,
                &(|n: &str| n.contains(&q)) as &dyn Fn(&str) -> bool,
            ] {
                let hits: Vec<_> = pool.iter().filter(|p| pred(&p.name.to_lowercase())).collect();
                if hits.len() == 1 {
                    return Some(hits[0].id);
                }
            }
        }
        None
    }

    pub fn load() -> State {
        let path = crate::paths::state_file();
        match std::fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str::<State>(&text) {
                Ok(mut s) => {
                    s.seed_mic_presets();
                    s.sync_setups();
                    s
                }
                Err(_) => {
                    // Keep the unreadable file for the user instead of silently losing it.
                    let _ = std::fs::rename(&path, path.with_extension("json.broken"));
                    State::default()
                }
            },
            Err(_) => State::default(),
        }
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = crate::paths::state_file();
        write_atomic(&path, serde_json::to_string_pretty(self).unwrap_or_default().as_bytes())
    }
}

/// Write via a temp file and rename, so readers never see half a file.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}
