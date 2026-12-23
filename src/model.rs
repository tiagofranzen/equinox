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

pub const BALANCE_LIMIT: f32 = 12.0;
pub const PREAMP_MIN: f32 = -30.0;
pub fn preamp_max(mic: bool) -> f32 {
    if mic { 24.0 } else { 12.0 }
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
    /// Follow the Windows default endpoint in the editor and recall its saved setup.
    Auto,
}

/// An explicit Flat choice is remembered too, so reconnecting never guesses again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoAssignment {
    pub id: String,
    pub name: String,
    pub setup: Option<u64>,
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
    /// Optional Rigol audio display, owned by the tray agent.
    pub scope: crate::scope::Settings,
    pub band_curves: bool,
    /// Shade the range of tuning most listeners like behind the graph.
    pub preferred_range: bool,
    /// The target is the in-ear one (earphones) rather than over-ear (headphones).
    pub target_in_ear: bool,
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
    /// Layout the user dragged to, in points; 0 means the built-in default.
    pub sidebar_w: f32,
    pub graph_h: f32,
    pub right_w: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            agent: true,
            hotkeys: true,
            level_matched_bypass: true,
            analyzer: true,
            scope: Default::default(),
            band_curves: true,
            preferred_range: true,
            target_in_ear: false,
            headroom: 0.0,
            accent: [125, 249, 255],
            advanced: false,
            setup_done: false,
            monitor_volume: 1.0,
            fix_enhancements: true,
            auto_update: true,
            sidebar_w: 0.0,
            graph_h: 0.0,
            right_w: 0.0,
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub auto_outputs: Vec<AutoAssignment>,
    /// Capture follows Windows independently of the playback mode.
    #[serde(default)]
    pub input_auto: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub auto_inputs: Vec<AutoAssignment>,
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
            auto_outputs: vec![],
            input_auto: false,
            auto_inputs: vec![],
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

fn valid_band(b: &Band) -> bool {
    (10.0..=22000.0).contains(&b.freq) && (-30.0..=30.0).contains(&b.gain) && (0.1..=30.0).contains(&b.q)
}

impl Profile {
    fn valid(&self) -> bool {
        (0..4).all(|i| (-12.0..=12.0).contains(&self.tone.get(i))) && self.bands.iter().all(valid_band)
    }
}

impl Chain {
    fn validate(&self, mic: bool, importing: bool) -> Result<(), String> {
        if !(0.0..=1.5).contains(&self.strength) {
            return Err("Correction strength must be between 0 and 150%".into());
        }
        if !(-BALANCE_LIMIT..=BALANCE_LIMIT).contains(&self.balance) {
            return Err("Balance must be between -12 and +12 dB".into());
        }
        // Older editors could freeze an automatic cut below -30 dB. Keep
        // existing attenuation until the user deliberately adjusts the control.
        if !self.preamp.is_finite() || (!self.auto_preamp && (self.preamp > preamp_max(mic) || (importing && self.preamp < PREAMP_MIN))) {
            return Err(format!("Preamp must be between {PREAMP_MIN} and {} dB", preamp_max(mic)));
        }
        if let Some(c) = &self.correction {
            if !c.filters.iter().all(valid_band) {
                return Err("Invalid correction frequency, gain or Q".into());
            }
            if c.graphic.iter().any(|&(hz, db)| !hz.is_finite() || hz <= 0.0 || !db.is_finite())
                || c.graphic.windows(2).any(|p| p[0].0 >= p[1].0)
            {
                return Err("Curve frequencies must be positive and strictly increasing, with finite gains".into());
            }
        }
        Ok(())
    }
}

impl SetupFile {
    fn validate(&self) -> Result<(), String> {
        if self.equinox_setup != 1 {
            return Err(format!(
                "Unsupported setup version {}. This build reads version 1.",
                self.equinox_setup
            ));
        }
        if self.name.trim().is_empty() {
            return Err("Setup name is empty".into());
        }
        if self.chain.profile != self.profile.as_ref().map(|p| p.id) {
            return Err("Setup profile is missing or does not match the EQ chain".into());
        }
        if self.profile.as_ref().is_some_and(|p| !p.valid()) {
            return Err("Invalid EQ frequency, gain, Q or tone value".into());
        }
        self.chain.validate(self.mic, true)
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
        while self
            .setups
            .iter()
            .any(|x| x.mic == mic && x.name.to_lowercase() == name.to_lowercase())
        {
            name = format!("{base} {n}");
            n += 1;
        }
        name
    }

    pub fn auto_output(&self, id: &str) -> Option<&AutoAssignment> {
        self.auto_outputs.iter().find(|d| d.id.eq_ignore_ascii_case(id))
    }

    pub fn auto_input(&self, id: &str) -> Option<&AutoAssignment> {
        self.auto_inputs.iter().find(|d| d.id.eq_ignore_ascii_case(id))
    }

    pub fn is_auto(&self, target: &Target) -> bool {
        match target {
            Target::Device(_) => self.mode == Mode::Auto,
            Target::Mic(_) => self.input_auto,
            Target::Global => false,
        }
    }

    pub fn auto_setup(&self, id: &str) -> Option<&Setup> {
        self.setup(self.auto_output(id)?.setup?).filter(|s| !s.mic)
    }

    /// Keep a link, never a snapshot. Renames and later edits follow the setup ID.
    pub fn assign_output(&mut self, id: &str, name: &str, setup: Option<u64>) -> bool {
        self.assign(&Target::Device(id.into()), name, setup)
    }

    pub fn assign(&mut self, target: &Target, name: &str, setup: Option<u64>) -> bool {
        let mic = target.is_mic();
        let (Target::Device(id) | Target::Mic(id)) = target else {
            return false;
        };
        if id.is_empty() || setup.is_some_and(|sid| self.setup(sid).is_none_or(|s| s.mic != mic)) {
            return false;
        }
        if mic {
            // Capture sections are rendered for each known microphone.
            let label = self.mic_mut(id, name).name.clone();
            Self::remember_assignment(&mut self.auto_inputs, id, &label, setup);
        } else {
            Self::remember_assignment(&mut self.auto_outputs, id, name, setup);
        }
        true
    }

    fn remember_assignment(links: &mut Vec<AutoAssignment>, id: &str, name: &str, setup: Option<u64>) {
        if let Some(link) = links.iter_mut().find(|d| d.id.eq_ignore_ascii_case(id)) {
            link.setup = setup;
            if !name.is_empty() {
                link.name = name.into();
            }
        } else {
            links.push(AutoAssignment {
                id: id.to_ascii_lowercase(),
                name: name.into(),
                setup,
            });
        }
    }

    // Global and manual input and output editors keep a writable chain for their
    // active setup. Auto must edit that same chain, or the next sync would
    // replace its changes. Several endpoints may intentionally share a setup.
    fn auto_chain(&self, target: &Target) -> &Chain {
        let Some(s) = self.active_setup_for(target).and_then(|id| self.setup(id)) else {
            return &Chain::FLAT;
        };
        if !s.mic && self.active_setup == Some(s.id) {
            return &self.global;
        }
        let entries = if s.mic { &self.mics } else { &self.devices };
        entries
            .iter()
            .find(|d| (s.mic || !d.follow_global) && d.active_setup == Some(s.id))
            .map_or(&s.chain, |d| &d.chain)
    }

    fn auto_chain_mut(&mut self, target: &Target) -> &mut Chain {
        let mic = target.is_mic();
        let sid = if let Some(sid) = self.active_setup_for(target) {
            sid
        } else {
            // The first deliberate edit of an unassigned endpoint starts from flat.
            let name = match target {
                Target::Mic(id) => self.mic(id).map(|d| &d.name),
                Target::Device(id) => self.auto_output(id).map(|d| &d.name),
                Target::Global => unreachable!(),
            }
            .filter(|n| !n.is_empty())
            .cloned()
            .unwrap_or_else(|| if mic { "New microphone" } else { "New output" }.into());
            self.add_setup(target, &name)
        };
        if !mic && self.active_setup == Some(sid) {
            return &mut self.global;
        }
        let entries = if mic { &mut self.mics } else { &mut self.devices };
        if let Some(d) = entries
            .iter_mut()
            .find(|d| (mic || !d.follow_global) && d.active_setup == Some(sid))
        {
            return &mut d.chain;
        }
        &mut self.setups.iter_mut().find(|s| s.id == sid).expect("existing setup").chain
    }

    pub fn owner(&self, target: &Target) -> Target {
        if self.owns_chain(target) { target.clone() } else { Target::Global }
    }

    /// The setup `target` (the global output chain, an owned output device, or a microphone) follows.
    pub fn active_setup_for(&self, target: &Target) -> Option<u64> {
        match target {
            Target::Mic(id) => {
                if self.input_auto
                    && let Some(link) = self.auto_input(id)
                {
                    return link.setup;
                }
                self.mic(id).and_then(|d| d.active_setup)
            }
            Target::Device(id) if self.mode == Mode::Auto => self.auto_setup(id).map(|s| s.id),
            Target::Device(id) if self.owns_chain(target) => self.device(id).and_then(|d| d.active_setup),
            _ => self.active_setup,
        }
    }

    pub fn set_active_setup(&mut self, target: &Target, id: Option<u64>) {
        if self.is_auto(target) {
            self.assign(target, "", id);
            return;
        }
        let target = &self.owner(target);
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

    /// Prefer an exact name. Partial matches must be unambiguous, even for deletion.
    pub fn find_setup(&self, query: &str, mic: bool) -> Option<u64> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return None;
        }
        let pool = self.setups.iter().filter(|x| x.mic == mic);
        for matches in [
            (|s: &str, q: &str| s == q) as fn(&str, &str) -> bool,
            |s, q| s.starts_with(q),
            |s, q| s.contains(q),
        ] {
            let mut hits = pool.clone().filter(|x| matches(&x.name.to_lowercase(), &q));
            if let Some(first) = hits.next() {
                return hits.next().is_none().then_some(first.id);
            }
        }
        None
    }

    pub fn rename_setup(&mut self, id: u64, name: &str) -> Result<(), String> {
        let name = name.trim();
        let mic = self.setup(id).ok_or("Setup no longer exists")?.mic;
        if name.is_empty() {
            return Err("Enter a setup name".into());
        }
        if self
            .setups
            .iter()
            .any(|s| s.id != id && s.mic == mic && s.name.to_lowercase() == name.to_lowercase())
        {
            return Err(format!("A setup named “{name}” already exists"));
        }
        self.setups.iter_mut().find(|s| s.id == id).unwrap().name = name.into();
        Ok(())
    }

    pub fn remove_setup(&mut self, target: &Target, id: u64) {
        if !self.is_auto(target)
            && self.active_setup_for(target) == Some(id)
            && let Some(next) = self.setups.iter().find(|x| x.mic == target.is_mic() && x.id != id).map(|x| x.id)
        {
            self.apply_setup(target, next);
        }
        self.delete_setup(id);
        self.sync_setups();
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
            self.profiles.push(Profile {
                id: pid,
                name,
                private: true,
                ..p
            });
            chain.profile = Some(pid);
        }
        let nid = self.new_id();
        let name = self.unique_setup_name(&format!("{} copy", src.name), src.mic);
        self.setups.push(Setup {
            id: nid,
            name,
            chain,
            mic: src.mic,
        });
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
        f.validate()?;
        let mut chain = f.chain;
        chain.profile = None;
        if let Some(p) = f.profile {
            let pid = self.new_id();
            let name = self.unique_name(&p.name);
            self.profiles.push(Profile {
                id: pid,
                name,
                mic,
                private: true,
                ..p
            });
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
        if self.is_auto(target) {
            self.assign(target, "", Some(id));
            return;
        }
        if let Some(x) = self.setups.iter().find(|x| x.id == id && x.mic == target.is_mic()) {
            let chain = x.chain.clone();
            *self.chain_mut(target) = chain;
            self.set_active_setup(target, Some(id));
        }
    }

    pub fn delete_setup(&mut self, id: u64) {
        self.setups.retain(|x| x.id != id);
        for link in self.auto_outputs.iter_mut().chain(&mut self.auto_inputs) {
            if link.setup == Some(id) {
                link.setup = None;
            }
        }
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
        self.profiles.push(Profile {
            id: nid,
            private: true,
            ..p
        });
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

    /// Copy on the first actual edit, regardless of which editor is open.
    pub fn edit_band(&mut self, target: &Target, index: usize) -> Option<&mut Band> {
        self.profile(self.chain(target).profile?)?.bands.get(index)?;
        let id = self.editable_profile(target);
        self.profile_mut(id)?.bands.get_mut(index)
    }

    /// Keep every active setup equal to the sound it is applied to (edits save
    /// themselves) and drop private profiles nothing uses any more. Never
    /// creates setups automatically — setups are only created explicitly by the user.
    pub fn sync_setups(&mut self) {
        self.sync_manual_chains();
        self.adopt_owned_setups();
        self.gc_private();
    }

    // Only the original owners write back. Auto links may point at a different
    // setup or share one setup between multiple devices.
    fn sync_manual_chains(&mut self) {
        let owners = std::iter::once((self.active_setup, &self.global, false))
            .chain(
                self.devices
                    .iter()
                    .filter(|d| !d.follow_global)
                    .map(|d| (d.active_setup, &d.chain, false)),
            )
            .chain(self.mics.iter().map(|d| (d.active_setup, &d.chain, true)));
        for (sid, chain, mic) in owners {
            if let Some(id) = sid
                && let Some(s) = self.setups.iter_mut().find(|s| s.id == id && s.mic == mic)
                && s.chain != *chain
            {
                s.chain = chain.clone();
            }
        }
    }

    /// One-time upgrade: setups used to share profiles from a common library.
    /// Give each its own private copy (the live sound wins over the saved one).
    fn adopt_owned_setups(&mut self) {
        if self.setups_owned {
            return;
        }
        self.setups_owned = true;
        for i in 0..self.setups.len() {
            let sid = self.setups[i].id;
            let Some(pid) = self.setups[i].chain.profile else { continue };
            if self.profile(pid).is_none_or(|p| p.private) {
                continue;
            }
            let Some(new) = self.fork_profile(pid) else { continue };
            self.setups[i].chain.profile = Some(new);
            if self.active_setup == Some(sid) {
                self.global.profile = Some(new);
            }
            for d in self.devices.iter_mut().chain(&mut self.mics) {
                if d.active_setup == Some(sid) {
                    d.chain.profile = Some(new);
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
        used.extend(self.rules.iter().filter_map(|r| match r.action {
            Action::UseProfile { profile, .. } => Some(profile),
            _ => None,
        }));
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

    /// How many starter output profiles are not in the list (by name).
    pub fn missing_starter_presets(&self) -> usize {
        crate::presets::builtin()
            .iter()
            .filter(|(name, ..)| !self.profiles_for(false).any(|p| p.name.eq_ignore_ascii_case(name)))
            .count()
    }

    /// Bring back any starter output profile that was deleted (matched by name,
    /// so renamed or edited ones are left alone). Returns the names added.
    pub fn restore_starter_presets(&mut self) -> Vec<String> {
        let mut added = Vec::new();
        for (name, tone, bands) in crate::presets::builtin() {
            if self.profiles_for(false).any(|p| p.name.eq_ignore_ascii_case(name)) {
                continue;
            }
            let id = self.new_id();
            self.profiles.push(Profile {
                id,
                name: name.to_string(),
                tone,
                bands,
                mic: false,
                private: false,
            });
            added.push(name.to_string());
        }
        added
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
        let chain = Chain::FLAT;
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
            // Unlinked inputs retain their existing per-mic EQ, including
            // custom corrections that have never been saved as a setup.
            Target::Mic(id) if !self.input_auto || self.auto_input(id).is_none() => self.mic(id).map(|d| &d.chain).unwrap_or(&Chain::FLAT),
            _ if self.is_auto(target) => self.auto_chain(target),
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
            Target::Device(id) => {
                self.mode == Mode::Auto || self.mode == Mode::PerDevice && self.device(id).is_some_and(|d| !d.follow_global)
            }
        }
    }

    /// Mutable chain for a target; device targets that follow global edit global.
    pub fn chain_mut(&mut self, target: &Target) -> &mut Chain {
        if let Target::Mic(id) = target
            && (!self.input_auto
                || (self.auto_input(id).is_none() && self.mic(id).is_some_and(|m| m.active_setup.is_some() || m.chain != Chain::FLAT)))
        {
            return &mut self.mic_mut(id, "").chain;
        }
        if self.is_auto(target) {
            return self.auto_chain_mut(target);
        }
        if let Target::Device(id) = target
            && self.owns_chain(target)
            && let Some(i) = self.devices.iter().position(|d| d.id.eq_ignore_ascii_case(id))
        {
            return &mut self.devices[i].chain;
        }
        &mut self.global
    }

    pub fn follow_default(&mut self, id: &str) {
        if let Some(d) = self.devices.iter_mut().find(|d| d.id.eq_ignore_ascii_case(id)) {
            d.follow_global = true;
            d.active_setup = None;
            d.chain = Chain::FLAT;
        }
    }

    /// Give a device its own chain, starting from a copy of global.
    pub fn detach_device(&mut self, id: &str, name: &str) {
        self.mode = Mode::PerDevice;
        if self.device(id).is_some_and(|d| !d.follow_global) {
            return;
        }
        let global = self.own_chain(self.global.clone());
        let d = self.device_mut(id, name);
        if d.follow_global {
            d.active_setup = None;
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

    /// An explicit library edit (-p) must leave saved setups sounding as before.
    pub fn preserve_setups_using(&mut self, id: u64) -> usize {
        let ids: Vec<_> = self.setups.iter().filter(|s| s.chain.profile == Some(id)).map(|s| s.id).collect();
        for &sid in &ids {
            let Some(copy) = self.fork_profile(id) else { continue };
            if let Some(s) = self.setups.iter_mut().find(|s| s.id == sid) {
                s.chain.profile = Some(copy);
            }
            if self.active_setup == Some(sid) {
                self.global.profile = Some(copy);
            }
            for d in self.devices.iter_mut().chain(&mut self.mics) {
                if d.active_setup == Some(sid) {
                    d.chain.profile = Some(copy);
                }
            }
        }
        ids.len()
    }

    pub fn delete_profile(&mut self, id: u64) {
        self.preserve_setups_using(id);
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
            && self.profile(id).is_some_and(|p| !p.private && mic.is_none_or(|m| m == p.mic))
        {
            return Some(id);
        }
        let kinds: &[Option<bool>] = if mic.is_some() { &[mic, None] } else { &[None] };
        for kind in kinds {
            let pool: Vec<&Profile> = self
                .profiles
                .iter()
                .filter(|p| !p.private && kind.is_none_or(|m| p.mic == m))
                .collect();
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

    pub fn validate(&self) -> Result<(), String> {
        if self
            .auto_outputs
            .iter()
            .any(|d| d.setup.is_some_and(|id| self.setup(id).is_none_or(|s| s.mic)))
        {
            return Err("Auto assignment references a missing output setup".into());
        }
        if self
            .auto_inputs
            .iter()
            .any(|d| self.mic(&d.id).is_none() || d.setup.is_some_and(|id| self.setup(id).is_none_or(|s| !s.mic)))
        {
            return Err("Auto assignment references a missing microphone or input setup".into());
        }
        if !self.profiles.iter().all(Profile::valid) {
            return Err("Invalid EQ frequency, gain, Q or tone value".into());
        }
        if !self.settings.headroom.is_finite()
            || !self.settings.monitor_volume.is_finite()
            || self
                .rules
                .iter()
                .any(|r| matches!(r.action, Action::Strength {value, ..} if !value.is_finite()))
        {
            return Err("Invalid sound setting".into());
        }
        self.global.validate(false, false)?;
        for d in &self.devices {
            d.chain.validate(false, false)?;
        }
        for m in &self.mics {
            m.chain.validate(true, false)?;
        }
        for s in &self.setups {
            s.chain.validate(s.mic, false)?;
        }
        Ok(())
    }
}

/// A unique sibling avoids collisions between concurrent cache refreshes.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    loop {
        let tmp = path.with_extension(format!("{}.{}.tmp", std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed)));
        let mut f = match std::fs::File::create_new(&tmp) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            result => result?,
        };
        let result = f.write_all(bytes);
        drop(f);
        let result = result.and_then(|_| std::fs::rename(&tmp, path));
        if result.is_err() {
            let _ = std::fs::remove_file(tmp);
        }
        return result;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn detaching_again_preserves_the_saved_setup() {
        let mut s = State::default();
        let t = Target::Device("dac".into());
        s.detach_device("dac", "DAC");
        let id = s.add_setup(&t, "Studio");
        s.chain_mut(&t).balance = 3.0;
        s.sync_setups();
        let saved = s.setup(id).unwrap().chain.clone();

        s.device_mut("dac", "DAC").follow_global = true;
        s.sync_setups();
        s.detach_device("dac", "DAC");
        s.sync_setups();

        assert_eq!(s.setup(id).unwrap().chain, saved);
        assert_eq!(s.active_setup_for(&t), None);
    }

    #[test]
    fn setup_import_is_validated_before_changes() {
        let mut s = State::default();
        let id = s.add_setup(&Target::Global, "Test");
        let text = s.export_setup(id).unwrap();
        let original = s.clone();
        let mut value: serde_json::Value = serde_json::from_str(&text).unwrap();
        for (path, number) in [
            ("/equinox_setup", 42),
            ("/chain/balance", 24),
            ("/chain/strength", 2),
            ("/profile/tone/bass", -18),
        ] {
            let item = value.pointer_mut(path).unwrap();
            let old = item.take();
            *item = number.into();
            assert!(s.import_setup(&Target::Global, &value.to_string()).is_err());
            assert_eq!(s, original);
            *value.pointer_mut(path).unwrap() = old;
        }
        let copy = s.import_setup(&Target::Global, &text).unwrap();
        assert_ne!(copy, id);
        assert!(s.rename_setup(copy, "test").is_err());
        assert_eq!(s.find_setup("tes", false), None);
        assert_eq!(s.find_setup("Test", false), Some(id));
    }
}

#[cfg(test)]
mod restore_tests {
    use super::*;

    #[test]
    fn restores_only_what_was_deleted() {
        let mut s = State::default();
        assert!(s.restore_starter_presets().is_empty(), "nothing is missing on a fresh state");
        assert_eq!(s.missing_starter_presets(), 0);

        let id = s.find_profile("bass boost").unwrap();
        s.delete_profile(id);
        assert_eq!(s.missing_starter_presets(), 1);
        let n = s.profiles.len();
        assert_eq!(s.restore_starter_presets(), vec!["Bass Boost".to_string()]);
        assert_eq!(s.profiles.len(), n + 1);
        let p = s.profile(s.find_profile("bass boost").unwrap()).unwrap();
        assert_eq!((p.tone.bass, p.tone.warmth), (6.0, 1.0));
        assert!(s.restore_starter_presets().is_empty(), "a second call adds nothing");

        // Matching is by name: a renamed starter profile counts as missing.
        let warm = s.find_profile("warm").unwrap();
        s.profile_mut(warm).unwrap().name = "My warm".into();
        assert_eq!(s.restore_starter_presets(), vec!["Warm".to_string()]);
    }
}
