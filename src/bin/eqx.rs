//! eqx: the equinox command line. Everything the app can do, scriptable.
//! Changes are saved to the same state file the app and tray agent watch,
//! so a running app updates live.

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result, anyhow, bail};
use clap::{Parser, Subcommand, ValueEnum};
use serde_json::json;

use equinox::apo;
use equinox::autoeq;
use equinox::devices::{self, AudioDevice};
use equinox::dsp;
use equinox::engine::{self, Resolved};
use equinox::eqtext;
#[cfg(windows)]
use equinox::miclib;
use equinox::model::{Action, Band, Correction, FilterKind, Mode, Profile, State, Target, Tone, Trigger};
use equinox::model::{BALANCE_LIMIT, PREAMP_MIN, preamp_max};
use equinox::store::Store;
use equinox::sys;

fn finite(raw: &str) -> Result<f32, String> {
    raw.parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or_else(|| "Enter a finite number".to_owned())
}

const EXAMPLES: &str = "\
EXAMPLES
  eqx status                         what's applied where
  eqx scope output                   show Windows playback on the Rigol
  eqx scope input                    show the default microphone on the Rigol
  eqx setup new Studio               save this sound as a setup
  eqx setup use Studio               switch to a complete setup
  eqx use \"bass boost\"               switch profile (current device, or everywhere)
  eqx use vocal -d headphones        per-device: give the headphones their own profile
  eqx toggle                         A/B: bypass on/off (level-matched)
  eqx autoeq apply hd 600            find a headphone in AutoEq and correct it
  eqx strength 70                    blend the correction to 70%
  eqx tone --bass 3 --air -1         simple-mode sliders
  eqx band add pk 3000 -2.5 2        add a peak filter: type, Hz, dB, Q
  eqx curve                          draw the response in the terminal
  eqx import my.txt --correction     load an Equalizer APO / AutoEq / REW / CSV file

MICROPHONES
  eqx mic list                       input devices
  eqx mode auto --mic default        follow the Windows input (manual to switch back)
  eqx setup use Voice --mic default  remember Voice for this microphone in Auto
  eqx mic apply solocast             find a microphone in the library and correct it
  eqx use \"voice clarity\" --mic default    any command works on a microphone with --mic
  eqx tone --bass 2 --mic default
  eqx off --mic default              bypass the microphone EQ only
  eqx mic monitor                    hear yourself (Enter stops)

Devices (-d) match by name, GUID or 'default'; 'all' means the global chain.
--mic takes a microphone the same way and makes the command act on it.
";

#[derive(Parser)]
#[command(name = "eqx", version, about = "Control equinox, the system-wide equalizer", after_help = EXAMPLES, allow_negative_numbers = true)]
struct Cli {
    /// Machine-readable output.
    #[arg(long, global = true)]
    json: bool,
    /// Act on a microphone instead of an output: name, GUID or 'default'.
    #[arg(short = 'm', long, global = true, value_name = "MIC")]
    mic: Option<String>,
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Show the active setup (default when no command is given).
    Status,
    /// List output devices.
    Devices,
    /// List profiles.
    Profiles,
    /// Switch to a profile.
    Use {
        profile: String,
        #[arg(short, long)]
        device: Option<String>,
    },
    /// Turn the EQ on.
    On,
    /// Bypass the EQ.
    Off,
    /// Flip between on and bypassed.
    Toggle,
    /// Output mode, or input mode (auto/manual) with --mic default.
    Mode { mode: ModeArg },
    /// Preamp in dB, or "auto" to prevent clipping automatically.
    Preamp {
        #[arg(allow_hyphen_values = true)]
        value: String,
        #[arg(short, long)]
        device: Option<String>,
    },
    /// Left/right balance in dB (positive = right).
    Balance {
        #[arg(allow_hyphen_values = true)]
        #[arg(value_parser = finite)]
        db: f32,
        #[arg(short, long)]
        device: Option<String>,
    },
    /// Simple-mode tone sliders, in dB.
    Tone {
        #[arg(long, allow_hyphen_values = true)]
        #[arg(value_parser = finite)]
        bass: Option<f32>,
        #[arg(long, allow_hyphen_values = true)]
        #[arg(value_parser = finite)]
        warmth: Option<f32>,
        #[arg(long, allow_hyphen_values = true)]
        #[arg(value_parser = finite)]
        clarity: Option<f32>,
        #[arg(long, allow_hyphen_values = true)]
        #[arg(value_parser = finite)]
        air: Option<f32>,
        /// Reset all four to 0.
        #[arg(long)]
        reset: bool,
        /// Use a library preset. Explicit preset edits preserve existing setups.
        #[arg(short, long)]
        profile: Option<String>,
        #[arg(short, long)]
        device: Option<String>,
    },
    /// Edit parametric bands of a profile.
    Band {
        #[command(subcommand)]
        cmd: BandCmd,
        /// Use a library preset. Explicit preset edits preserve existing setups.
        #[arg(short, long, global = true)]
        profile: Option<String>,
        #[arg(short, long, global = true)]
        device: Option<String>,
    },
    /// Manage saved setups (complete chains: profile, correction, strength, preamp, balance).
    #[command(alias = "setups")]
    Setup {
        #[command(subcommand)]
        cmd: Option<SetupCmd>,
    },
    /// Create, copy, rename or delete profiles.
    Profile {
        #[command(subcommand)]
        cmd: ProfileCmd,
    },
    /// Import an EQ file as a new profile (or as a headphone correction).
    Import {
        file: PathBuf,
        #[arg(long)]
        name: Option<String>,
        /// Load as the device's headphone correction instead of a profile.
        #[arg(long)]
        correction: bool,
        #[arg(short, long)]
        device: Option<String>,
    },
    /// Export the full chain (or one profile) as an Equalizer APO / AutoEq text file.
    Export {
        /// Use a library preset. Explicit preset edits preserve existing setups.
        #[arg(short, long)]
        profile: Option<String>,
        #[arg(short, long)]
        device: Option<String>,
        #[arg(short, long)]
        out: Option<PathBuf>,
    },
    /// Headphone correction from the AutoEq database.
    Autoeq {
        #[command(subcommand)]
        cmd: AutoEqCmd,
    },
    #[cfg(windows)]
    /// Microphones: devices, the correction library, and hearing yourself.
    Mic {
        #[command(subcommand)]
        cmd: MicCmd,
    },
    /// How much of the headphone correction to apply, 0-150 %.
    Strength {
        #[arg(value_parser = finite)]
        percent: f32,
        #[arg(short, long)]
        device: Option<String>,
    },
    /// Draw the frequency response in the terminal.
    Curve {
        /// Show the saved curve without live automation or bypass.
        #[arg(long)]
        saved: bool,
        #[arg(short, long)]
        device: Option<String>,
    },
    #[cfg(windows)]
    /// Automation rules.
    Rules {
        #[command(subcommand)]
        cmd: Option<RuleCmd>,
    },
    #[cfg(windows)]
    /// Equalizer APO integration.
    Apo {
        #[command(subcommand)]
        cmd: ApoCmd,
    },
    #[cfg(windows)]
    /// Start the tray agent at sign-in.
    Startup { state: OnOff },
    #[cfg(windows)]
    /// Rigol Audio. Select output or input (default microphone), connect by local IPv4, or use on/off.
    /// Omit the argument to see the current source, destination and tray state.
    Scope { target: Option<String> },
    #[cfg(windows)]
    /// The background tray agent (rules, hotkeys).
    Agent { action: AgentArg },
    /// Start Easy Effects with the equinox preset (what the login entry runs).
    #[cfg(not(windows))]
    Reload,
    /// Open the equinox window.
    Open,
    /// Re-write the Equalizer APO config from the saved state.
    Apply,
    #[cfg(windows)]
    /// Check GitHub for a newer upstream release (this fork never self-updates).
    Update {
        #[arg(long)]
        check: bool,
    },
}

#[derive(Subcommand)]
enum BandCmd {
    /// List bands.
    List,
    /// Add a band: TYPE (pk, ls, hs, lp, hp, notch, bp), Hz, dB, Q.
    Add {
        kind: String,
        #[arg(value_parser = finite)]
        freq: f32,
        #[arg(allow_hyphen_values = true)]
        #[arg(value_parser = finite)]
        gain: Option<f32>,
        #[arg(value_parser = finite)]
        q: Option<f32>,
    },
    /// Change band N (1-based).
    Set {
        index: usize,
        #[arg(long)]
        kind: Option<String>,
        #[arg(long)]
        #[arg(value_parser = finite)]
        freq: Option<f32>,
        #[arg(long, allow_hyphen_values = true)]
        #[arg(value_parser = finite)]
        gain: Option<f32>,
        #[arg(long)]
        #[arg(value_parser = finite)]
        q: Option<f32>,
        #[arg(long)]
        on: bool,
        #[arg(long)]
        off: bool,
    },
    /// Remove band N (1-based).
    Rm { index: usize },
    /// Remove all bands.
    Clear,
}

#[derive(Subcommand)]
enum SetupCmd {
    /// Keep an input or output flat in Auto until another setup is chosen.
    Unassign {
        #[arg(short, long)]
        device: Option<String>,
    },
    /// List saved setups.
    List {
        #[arg(short, long)]
        device: Option<String>,
    },
    /// Switch to a saved setup.
    Use {
        setup: String,
        #[arg(short, long)]
        device: Option<String>,
    },
    /// Save the current sound as a new setup.
    New {
        name: String,
        #[arg(short, long)]
        device: Option<String>,
    },
    /// Duplicate a saved setup and switch to the copy.
    #[command(alias = "copy")]
    Duplicate {
        setup: String,
        #[arg(short, long)]
        device: Option<String>,
    },
    /// Rename a saved setup.
    Rename { setup: String, name: String },
    /// Delete a saved setup.
    Rm {
        setup: String,
        #[arg(short, long)]
        device: Option<String>,
    },
    /// Import a .setup.json file and switch to it.
    Import {
        file: PathBuf,
        #[arg(short, long)]
        device: Option<String>,
    },
    /// Export a setup as a .setup.json file (or stdout).
    Export {
        setup: String,
        #[arg(short, long)]
        out: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum ProfileCmd {
    /// New flat profile.
    New {
        name: String,
    },
    /// Copy a profile.
    Copy {
        from: String,
        name: Option<String>,
    },
    Rename {
        profile: String,
        name: String,
    },
    Rm {
        profile: String,
    },
    /// Bring back any deleted starter profile (Bass Boost, Warm, ...), original settings.
    Restore,
}

#[derive(Subcommand)]
enum AutoEqCmd {
    /// Search headphones.
    Search {
        query: Vec<String>,
        #[arg(short = 'n', long, default_value_t = 15)]
        limit: usize,
    },
    /// Apply the best match (or --pick N from the search list).
    Apply {
        query: Vec<String>,
        #[arg(long)]
        pick: Option<usize>,
        #[arg(short, long)]
        device: Option<String>,
        /// 0-150 %.
        #[arg(long)]
        #[arg(value_parser = finite)]
        strength: Option<f32>,
    },
    /// Remove the headphone correction.
    Clear {
        #[arg(short, long)]
        device: Option<String>,
    },
    /// Guess headphone models from connected device names.
    Suggest,
    /// Re-download the AutoEq index.
    Refresh,
}

#[cfg(windows)]
#[derive(Subcommand)]
enum MicCmd {
    /// List input devices.
    List,
    /// Search the microphone library (no query lists everything).
    Search {
        query: Vec<String>,
        #[arg(short = 'n', long, default_value_t = 60)]
        limit: usize,
    },
    /// Apply the best match (or --pick N from the search list) to a microphone.
    Apply {
        query: Vec<String>,
        #[arg(long)]
        pick: Option<usize>,
        /// The microphone to correct (default: the default input).
        #[arg(short, long)]
        device: Option<String>,
        /// 0-150 %.
        #[arg(long)]
        #[arg(value_parser = finite)]
        strength: Option<f32>,
    },
    /// Remove the microphone correction.
    Clear {
        #[arg(short, long)]
        device: Option<String>,
    },
    /// Guess microphone models from connected device names.
    Suggest,
    /// Re-download the microphone library.
    Refresh,
    /// Turn off a Windows enhancement (Voice Clarity) that keeps the EQ from reaching the microphone.
    Fix {
        #[arg(short, long)]
        device: Option<String>,
    },
    /// Measure whether the EQ really reaches the microphone (compares its raw and processed signal).
    Check {
        #[arg(short, long)]
        device: Option<String>,
        /// How long to listen.
        #[arg(long, default_value_t = 3.0)]
        #[arg(value_parser = finite)]
        seconds: f32,
    },
    /// Hear yourself: play the microphone, EQ included, through the default output.
    Monitor {
        #[arg(short, long)]
        device: Option<String>,
        /// Playback volume, 0-200 %.
        #[arg(long, default_value_t = 100.0)]
        #[arg(value_parser = finite)]
        volume: f32,
        /// Stop after this many seconds instead of waiting for Enter.
        #[arg(long)]
        #[arg(value_parser = finite)]
        seconds: Option<f32>,
    },
}

#[cfg(windows)]
#[derive(Subcommand)]
enum RuleCmd {
    List,
    Enable { rule: String },
    Disable { rule: String },
    Rm { rule: String },
}

#[cfg(windows)]
#[derive(Subcommand)]
enum ApoCmd {
    /// Installation and hook status.
    Status,
    /// Point Equalizer APO's config.txt at equinox (backs up the old one).
    Hook,
    /// Restore the config.txt from before equinox.
    Release,
    /// Download and install Equalizer APO itself, then enable EQ on the default output.
    Install,
    /// Enable EQ on devices (installs Equalizer APO on them; one admin prompt).
    Enable { devices: Vec<String> },
    /// Remove Equalizer APO from devices.
    Disable { devices: Vec<String> },
    /// Open Equalizer APO's own Device Selector.
    Selector,
    /// Add (or repair) "Equinox" in Sound settings' Audio enhancements for
    /// microphones, and select it on the ones with the EQ (one admin prompt).
    Pack,
}

#[derive(Clone, Copy, ValueEnum)]
enum ModeArg {
    Global,
    Auto,
    #[value(alias = "per-device", alias = "device", alias = "perdevice", alias = "manual")]
    PerDevice,
}

#[cfg(windows)]
#[derive(Clone, Copy, ValueEnum)]
enum AgentArg {
    Start,
    Stop,
    Status,
}

#[cfg(windows)]
#[derive(Clone, Copy, ValueEnum)]
enum OnOff {
    On,
    Off,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("eqx: {e:#}");
            ExitCode::FAILURE
        }
    }
}

struct Ctx {
    store: Store,
    state: State,
    devices: Vec<AudioDevice>,
    mics: Vec<AudioDevice>,
    /// `--mic`: the command acts on this microphone.
    mic: Option<String>,
    json: bool,
}

impl Ctx {
    /// A microphone by name, GUID or 'default'. Its entry is created when `write`.
    fn mic_target(&mut self, query: &str, write: bool) -> Result<Target> {
        let d = if query.trim().eq_ignore_ascii_case("default") {
            devices::current_input(&self.mics)
        } else {
            devices::find(&self.mics, query)
        }
        .ok_or_else(|| anyhow!("no microphone matches '{query}' (see `eqx mic list`)"))?
        .clone();
        if write {
            self.state.mic_mut(&d.id, &d.label());
        }
        Ok(Target::Mic(d.id))
    }

    /// Which chain a command acts on. With --mic: that microphone. No -d: the
    /// default device in per-device mode, else global. An explicit device gets
    /// its own chain (switching to per-device mode if needed).
    fn target(&mut self, device: &Option<String>, write: bool) -> Result<Target> {
        if let Some(q) = self.mic.clone() {
            return self.mic_target(&q, write);
        }
        if self.state.mode == Mode::Auto {
            let d = match device {
                Some(q) => devices::find(&self.devices, q).ok_or_else(|| anyhow!("No output device matches '{q}'. Use eqx devices."))?,
                None => devices::current_output(&self.devices).context("No active Windows default playback device")?,
            };
            if write {
                let sid = self.state.auto_setup(&d.id).map(|s| s.id);
                self.state.assign_output(&d.id, &d.label(), sid);
            }
            return Ok(Target::Device(d.id.clone()));
        }
        let Some(q) = device else {
            return Ok(match (self.state.mode, self.devices.iter().find(|d| d.default)) {
                (Mode::PerDevice, Some(d)) => Target::Device(d.id.clone()),
                _ => Target::Global,
            });
        };
        if matches!(q.to_lowercase().as_str(), "all" | "global" | "*") {
            return Ok(Target::Global);
        }
        let d = devices::find(&self.devices, q)
            .ok_or_else(|| anyhow!("no output device matches '{q}' (see `eqx devices`)"))?
            .clone();
        if write && !self.state.owns_chain(&Target::Device(d.id.clone())) {
            if self.state.mode == Mode::Global {
                eprintln!("note: switched to per-device mode; other devices keep the global sound");
            }
            self.state.detach_device(&d.id, &d.label());
        }
        Ok(Target::Device(d.id))
    }

    fn target_name(&self, t: &Target) -> String {
        match t {
            Target::Global => "all devices".into(),
            Target::Device(id) => self
                .devices
                .iter()
                .find(|d| &d.id == id)
                .map(|d| d.label())
                .or_else(|| self.state.device(id).map(|d| d.name.clone()))
                .unwrap_or_else(|| id.clone()),
            Target::Mic(id) => self
                .mics
                .iter()
                .find(|d| &d.id == id)
                .map(|d| d.label())
                .or_else(|| self.state.mic(id).map(|d| d.name.clone()).filter(|n| !n.is_empty()))
                .unwrap_or_else(|| id.clone()),
        }
    }

    /// A setup by name, matching the kind (output or microphone) the command is about.
    fn find_setup(&self, query: &str) -> Result<u64> {
        self.state
            .find_setup(query, self.mic.is_some())
            .ok_or_else(|| anyhow!("no unique setup matches '{query}' (see `eqx setup list`)"))
    }

    /// A profile by name, preferring the kind (output or microphone) the command is about.
    fn find_profile(&self, query: &str) -> Result<u64> {
        self.state
            .find_profile_in(query, Some(self.mic.is_some()))
            .ok_or_else(|| anyhow!("no profile matches '{query}' (see `eqx profiles`)"))
    }

    fn profile_arg(&mut self, profile: &Option<String>, device: &Option<String>) -> Result<u64> {
        match profile {
            Some(p) => {
                let id = self.find_profile(p)?;
                let count = self.state.preserve_setups_using(id);
                if count > 0 {
                    eprintln!("Editing the library preset. Kept {count} saved setup(s) unchanged.");
                }
                Ok(id)
            }
            None => {
                let t = self.target(device, true)?;
                Ok(self.state.editable_profile(&t))
            }
        }
    }

    /// Save, push to Equalizer APO and warn about anything that keeps it from being heard.
    fn commit(&mut self) -> Result<()> {
        self.commit_with_rules().map(|_| ())
    }

    fn commit_with_rules(&mut self) -> Result<Vec<u64>> {
        self.store.save(&mut self.state).context("saving state")?;
        let ctx = engine::Context::capture(&self.state, &self.devices);
        let rep = self.store.publish(|| engine::apply(&self.state, &self.devices, &ctx))?;
        if let Some(e) = rep.error {
            eprintln!("warning: {e}");
        } else if !rep.hooked && cfg!(windows) {
            eprintln!("warning: Equalizer APO isn't loading equinox yet; run `eqx apo hook`");
        }
        // Easy Effects works on every output; the per-device checks below are Windows-only.
        if cfg!(not(windows)) {
            return Ok(rep.active_rules);
        }
        if self.mic.is_none()
            && let Some(d) = self.devices.iter().find(|d| d.default)
            && !d.apo
        {
            eprintln!(
                "warning: Equalizer APO isn't installed on '{}'; run `eqx apo enable default`",
                d.label()
            );
        }
        // A microphone with an EQ that the audio engine can't apply yet.
        for d in self.mics.iter().filter(|d| d.active && !d.apo) {
            if self.state.chain(&Target::Mic(d.id.clone())) != &equinox::model::Chain::FLAT {
                eprintln!(
                    "warning: Equalizer APO isn't installed on '{}'; run `eqx apo enable \"{}\"`",
                    d.label(),
                    d.interface
                );
            }
        }
        Ok(rep.active_rules)
    }

    fn print(&self, human: impl FnOnce() -> String, json: impl FnOnce() -> serde_json::Value) {
        if self.json {
            println!("{}", serde_json::to_string_pretty(&json()).unwrap());
        } else {
            let s = human();
            if !s.is_empty() {
                println!("{}", s.trim_end());
            }
        }
    }
}

#[cfg(windows)]
fn scope_command(target: Option<&str>, json: bool) -> Result<()> {
    use equinox::scope::{Control, Settings, Source};
    let control = Control::open()?;
    let scope = if let Some(target) = target {
        let address = match target {
            "input" | "output" | "off" | "on" => None,
            ip => Some(Settings::parse(ip).map_err(|e| anyhow!(e))?),
        };
        let connect = address.is_some() || target == "on";
        if target == "on" && Store::open()?.saved().settings.scope.address.is_none() {
            bail!("Set the scope address first with eqx scope <IPv4>");
        }
        // Stop the previous route before even reading state.json. A malformed
        // file must never prevent an emergency 'scope off'.
        let scope = control.change(|paused| {
            let mut store = Store::open()?;
            let mut state = store.saved().clone();
            let s = &mut state.settings;
            match target {
                "input" => s.scope.source = Source::Input,
                "output" => s.scope.source = Source::Output,
                "off" => s.scope.enabled = false,
                _ => {
                    s.scope.address = address.or(s.scope.address);
                    if s.scope.address.is_none() {
                        return Err(std::io::Error::other("Set the scope address first with eqx scope <IPv4>"));
                    }
                    s.scope.enabled = true;
                    s.agent = true;
                }
            }
            store.save_scope(&mut state, paused, connect)?;
            Ok(state.settings.scope)
        })?;
        // Picking a source must never start a stopped tray on its own.
        if connect && std::env::var_os("EQUINOX_HOME").is_none() {
            sys::start_agent().context("starting the tray agent")?;
        }
        scope
    } else {
        Store::open()?.saved().settings.scope.clone()
    };
    let agent = sys::agent_running();
    let paused = control.paused();
    let enabled = scope.enabled && !paused;
    if json {
        let status = json!({"address":scope.address, "enabled":enabled, "source":scope.source, "agent":agent, "paused":paused});
        println!("{}", serde_json::to_string_pretty(&status)?);
    } else {
        println!(
            "Rigol Audio {} · {} · {} · tray {}",
            if paused {
                "paused · settings error"
            } else if enabled {
                "on"
            } else {
                "off"
            },
            scope.source.label(),
            scope.address.map(|ip| ip.to_string()).unwrap_or_else(|| "no address".into()),
            if agent { "running" } else { "stopped" }
        );
    }
    Ok(())
}

fn run(cli: Cli) -> Result<()> {
    #[cfg(windows)]
    if let Some(Cmd::Scope { target }) = &cli.cmd {
        return scope_command(target.as_deref(), cli.json);
    }
    let store = Store::open()?;
    let mut c = Ctx {
        state: store.saved().clone(),
        store,
        devices: devices::list(),
        mics: devices::list_capture(),
        mic: cli.mic,
        json: cli.json,
    };
    match cli.cmd.unwrap_or(Cmd::Status) {
        Cmd::Status => status(&c),
        Cmd::Devices => {
            c.print(
                || {
                    let mut s = String::new();
                    for d in &c.devices {
                        s += &format!(
                            "{} {:<46} {:<8} {} {}\n",
                            if d.default { "▸" } else { " " },
                            d.label(),
                            if d.active { "active" } else { "unplugged" },
                            if d.apo { "APO ✓" } else { "APO ✗" },
                            d.id
                        );
                    }
                    s
                },
                || json!(c.devices.iter().map(|d| json!({"id": d.id, "name": d.label(), "active": d.active, "default": d.default, "apo": d.apo, "headphone": d.form.is_headphone()})).collect::<Vec<_>>()),
            );
            Ok(())
        }
        Cmd::Profiles => {
            let in_use: Vec<u64> = std::iter::once(&c.state.global)
                .chain(c.state.devices.iter().map(|d| &d.chain))
                .chain(c.state.mics.iter().map(|d| c.state.chain(&Target::Mic(d.id.clone()))))
                .filter_map(|ch| ch.profile)
                .collect();
            c.print(
                || {
                    let mut s = String::new();
                    for (mic, title) in [(false, "Outputs"), (true, "Microphones")] {
                        s += &format!("{title}\n");
                        for p in c.state.profiles_for(mic) {
                            s += &format!(
                                "{} {:>3}  {:<22} {}\n",
                                if in_use.contains(&p.id) { "●" } else { " " },
                                p.id,
                                p.name,
                                describe(p)
                            );
                        }
                    }
                    s
                },
                || serde_json::to_value(&c.state.profiles).unwrap(),
            );
            Ok(())
        }
        Cmd::Use { profile, device } => {
            let id = c.find_profile(&profile)?;
            let t = c.target(&device, true)?;
            c.state.chain_mut(&t).profile = Some(id);
            if t.is_mic() {
                c.state.mic_bypass = false;
            } else {
                c.state.bypass = false;
            }
            c.commit()?;
            let name = c.state.profile(id).unwrap().name.clone();
            c.print(
                || format!("{name} → {}", c.target_name(&t)),
                || json!({"profile": name, "target": c.target_name(&t)}),
            );
            Ok(())
        }
        Cmd::On => set_bypass(&mut c, Some(false)),
        Cmd::Off => set_bypass(&mut c, Some(true)),
        Cmd::Toggle => set_bypass(&mut c, None),
        Cmd::Mode { mode } if c.mic.is_some() => {
            c.state.input_auto = match mode {
                ModeArg::Global => bail!("Microphones support auto or manual mode"),
                ModeArg::Auto => true,
                ModeArg::PerDevice => false,
            };
            devices::link_new_inputs(&mut c.state, &c.mics);
            c.commit()?;
            let name = if c.state.input_auto { "auto" } else { "manual" };
            c.print(|| format!("input mode: {name}"), || json!({"input_mode": name}));
            Ok(())
        }
        Cmd::Mode { mode } => {
            c.state.mode = match mode {
                ModeArg::Global => Mode::Global,
                ModeArg::Auto => Mode::Auto,
                ModeArg::PerDevice => Mode::PerDevice,
            };
            devices::link_new_outputs(&mut c.state, &c.devices);
            c.commit()?;
            c.print(
                || format!("mode: {}", mode_name(c.state.mode)),
                || json!({"mode": mode_name(c.state.mode)}),
            );
            Ok(())
        }
        Cmd::Preamp { value, device } => {
            let t = c.target(&device, true)?;
            // Microphones often need real gain, outputs rarely do.
            let max = preamp_max(t.is_mic());
            let ch = c.state.chain_mut(&t);
            if value.eq_ignore_ascii_case("auto") {
                ch.auto_preamp = true;
            } else {
                ch.auto_preamp = false;
                ch.preamp = finite(value.trim_end_matches("dB").trim())
                    .map_err(|e| anyhow!(e))?
                    .clamp(PREAMP_MIN, max);
            }
            c.commit()?;
            let r = engine::resolve(&c.state, c.state.chain(&t));
            c.print(
                || format!("preamp {} on {}", dsp::fmt_db(r.preamp), c.target_name(&t)),
                || json!({"preamp": r.preamp}),
            );
            Ok(())
        }
        Cmd::Balance { db, device } => {
            let t = c.target(&device, true)?;
            let db = db.clamp(-BALANCE_LIMIT, BALANCE_LIMIT);
            c.state.chain_mut(&t).balance = db;
            c.commit()?;
            c.print(
                || format!("balance {} on {}", dsp::fmt_db(db), c.target_name(&t)),
                || json!({"balance": db}),
            );
            Ok(())
        }
        Cmd::Tone {
            bass,
            warmth,
            clarity,
            air,
            reset,
            profile,
            device,
        } => {
            let id = c.profile_arg(&profile, &device)?;
            let p = c.state.profile_mut(id).unwrap();
            if reset {
                p.tone = Tone::default();
            }
            for (i, v) in [bass, warmth, clarity, air].into_iter().enumerate() {
                if let Some(v) = v {
                    *p.tone.get_mut(i) = v.clamp(-12.0, 12.0);
                }
            }
            let (name, tone) = (p.name.clone(), p.tone);
            c.commit()?;
            c.print(
                || {
                    format!(
                        "{name}: bass {:+.1}  warmth {:+.1}  clarity {:+.1}  air {:+.1}",
                        tone.bass, tone.warmth, tone.clarity, tone.air
                    )
                },
                || serde_json::to_value(tone).unwrap(),
            );
            Ok(())
        }
        Cmd::Band { cmd, profile, device } => band(&mut c, cmd, &profile, &device),
        Cmd::Setup { cmd } => setup_cmd(&mut c, cmd.unwrap_or(SetupCmd::List { device: None })),
        Cmd::Profile { cmd } => profile_cmd(&mut c, cmd),
        Cmd::Import {
            file,
            name,
            correction,
            device,
        } => {
            let text = std::fs::read_to_string(&file).with_context(|| format!("reading {}", file.display()))?;
            let parsed = eqtext::parse(&text);
            for w in &parsed.warnings {
                eprintln!("warning: {w}");
            }
            if parsed.is_empty() {
                bail!("no filters or curve found in {}", file.display());
            }
            let stem = name.unwrap_or_else(|| file.file_stem().and_then(|s| s.to_str()).unwrap_or("Imported").to_string());
            let t = c.target(&device, true)?;
            if correction || !parsed.graphic.is_empty() {
                c.state.chain_mut(&t).correction = Some(Correction {
                    name: stem.clone(),
                    source: "Imported".into(),
                    filters: parsed.bands,
                    graphic: parsed.graphic,
                });
                c.commit()?;
                c.print(
                    || format!("correction '{stem}' → {}", c.target_name(&t)),
                    || json!({"correction": stem}),
                );
            } else {
                let id = c.state.new_id();
                let name = c.state.unique_name(&stem);
                let n = parsed.bands.len();
                c.state.profiles.push(Profile {
                    id,
                    name: name.clone(),
                    tone: Tone::default(),
                    bands: parsed.bands,
                    mic: t.is_mic(),
                    private: false,
                });
                c.state.chain_mut(&t).profile = Some(id);
                c.commit()?;
                c.print(
                    || format!("imported {n} filters as '{name}' → {}", c.target_name(&t)),
                    || json!({"profile": name, "id": id, "filters": n}),
                );
            }
            Ok(())
        }
        Cmd::Export { profile, device, out } => {
            let text = match &profile {
                Some(p) => {
                    let id = c.find_profile(p)?;
                    let bands = c.state.profile(id).unwrap().filters();
                    eqtext::export(dsp::auto_preamp(&bands, &[], 0.0), &bands, &[])
                }
                None => {
                    let t = c.target(&device, false)?;
                    let r = engine::resolve(&c.state, c.state.chain(&t));
                    eqtext::export(r.preamp, &r.all(), &r.graphic)
                }
            };
            match out {
                Some(path) => {
                    std::fs::write(&path, &text)?;
                    eprintln!("wrote {}", path.display());
                }
                None => print!("{text}"),
            }
            Ok(())
        }
        Cmd::Autoeq { cmd } => autoeq_cmd(&mut c, cmd),
        #[cfg(windows)]
        Cmd::Mic { cmd } => mic_cmd(&mut c, cmd),
        Cmd::Strength { percent, device } => {
            let t = c.target(&device, true)?;
            let ch = c.state.chain_mut(&t);
            if ch.correction.is_none() {
                let hint = if t.is_mic() {
                    "eqx mic apply <model>"
                } else {
                    "eqx autoeq apply <model>"
                };
                bail!("{} has no correction (try `{hint}`)", c.target_name(&t));
            }
            let percent = percent.clamp(0.0, 150.0);
            ch.strength = percent / 100.0;
            c.commit()?;
            c.print(
                || format!("correction strength {percent:.0}% on {}", c.target_name(&t)),
                || json!({"strength": percent / 100.0}),
            );
            Ok(())
        }
        Cmd::Curve { device, saved } => {
            let t = c.target(&device, false)?;
            let ctx = engine::Context::capture(&c.state, &c.devices);
            let (eff, _) = engine::effective(&c.state, &ctx);
            let state = if saved { &c.state } else { &eff };
            let bypassed = !saved && state.bypassed(&t);
            let mut r = engine::resolve(state, state.chain(&t));
            if bypassed {
                let preamp = if state.settings.level_matched_bypass { r.preamp } else { 0.0 };
                r = Resolved {
                    preamp,
                    ..Default::default()
                };
            }
            c.print(
                || {
                    if bypassed {
                        format!("Bypassed\n{}", ascii_curve(&r))
                    } else {
                        ascii_curve(&r)
                    }
                },
                || {
                    let f = dsp::log_freqs(64, dsp::F_MIN, dsp::F_MAX);
                    let g = dsp::response(&r.all(), &r.graphic, &f);
                    json!({"freqs": f, "db": g, "preamp": r.preamp, "bypassed": bypassed})
                },
            );
            Ok(())
        }
        #[cfg(windows)]
        Cmd::Rules { cmd } => rules_cmd(&mut c, cmd.unwrap_or(RuleCmd::List)),
        #[cfg(windows)]
        Cmd::Apo { cmd } => apo_cmd(&mut c, cmd),
        #[cfg(windows)]
        Cmd::Startup { state } => {
            if matches!(state, OnOff::On) && !c.state.settings.agent {
                c.state.settings.agent = true;
                c.store.save(&mut c.state)?;
            }
            sys::set_autostart(matches!(state, OnOff::On)).context("updating the Run key")?;
            if matches!(state, OnOff::On) {
                sys::start_agent().context("starting the tray agent")?;
            }
            c.print(
                || format!("start at sign-in: {}", if sys::autostart_enabled() { "on" } else { "off" }),
                || json!({"startup": sys::autostart_enabled()}),
            );
            Ok(())
        }
        #[cfg(windows)]
        Cmd::Scope { .. } => unreachable!("handled before device enumeration"),
        #[cfg(windows)]
        Cmd::Agent { action } => {
            match action {
                AgentArg::Start => {
                    if !c.state.settings.agent {
                        c.state.settings.agent = true;
                        c.store.save(&mut c.state)?;
                    }
                    sys::start_agent().context("starting the tray agent")?;
                    std::thread::sleep(std::time::Duration::from_millis(600));
                }
                AgentArg::Stop => sys::stop_agent(),
                AgentArg::Status => {}
            }
            let running = sys::agent_running();
            c.print(
                || format!("agent: {}", if running { "running" } else { "stopped" }),
                || json!({"running": running}),
            );
            Ok(())
        }
        #[cfg(not(windows))]
        Cmd::Reload => {
            c.commit()?;
            let flavor = equinox::easyeffects::flavor().ok_or_else(|| anyhow!("Easy Effects is not installed"))?;
            equinox::easyeffects::load_wait(flavor, &equinox::easyeffects::current_name());
            if let Some(mic) = equinox::easyeffects::current_mic_name() {
                equinox::easyeffects::load_wait(flavor, &mic);
            }
            c.print(|| "loaded".into(), || json!({"loaded": true}));
            Ok(())
        }
        Cmd::Open => {
            sys::open_app();
            Ok(())
        }
        Cmd::Apply => {
            c.commit()?;
            c.print(|| "applied".into(), || json!({"applied": true}));
            Ok(())
        }
        #[cfg(windows)]
        Cmd::Update { check: _ } => {
            let current = equinox::update::current_version();
            let Some(rel) = equinox::update::check().map_err(|e| anyhow!(e))? else {
                c.print(
                    || format!("equinox {current} is the latest release"),
                    || json!({"current": current, "available": null, "self_update": false}),
                );
                return Ok(());
            };
            let url = equinox::update::RELEASES_PAGE;
            c.print(
                || {
                    format!(
                        "equinox {} is available upstream (you have {current}). This fork doesn't self-update; see {url}",
                        rel.version
                    )
                },
                || json!({"current": current, "available": rel.version, "self_update": false, "releases_url": url}),
            );
            Ok(())
        }
    }
}

/// Outputs and microphones bypass separately; --mic picks the microphone side.
fn set_bypass(c: &mut Ctx, bypass: Option<bool>) -> Result<()> {
    let mic = c.mic.is_some();
    let flag = if mic { &mut c.state.mic_bypass } else { &mut c.state.bypass };
    *flag = bypass.unwrap_or(!*flag);
    let saved_on = !*flag;
    let active = c.commit_with_rules()?;
    let forced = if mic { None } else { engine::bypass_override(&c.state, &active) };
    let on = forced.map_or(saved_on, |(_, bypassed)| !bypassed);
    let what = if mic { "microphone EQ" } else { "EQ" };
    let label = |on| if on { "on" } else { "bypassed" };
    c.print(
        || {
            if let Some((id, _)) = forced {
                format!("{what} {} under rule {id} · saved setting {}", label(on), label(saved_on))
            } else {
                format!("{what} {}", label(on))
            }
        },
        || json!({"enabled": on, "saved_enabled":saved_on,"rule":forced.map(|(id,_)|id),"microphones": mic}),
    );
    Ok(())
}

fn mode_name(m: Mode) -> &'static str {
    match m {
        Mode::Global => "global",
        Mode::Auto => "auto",
        Mode::PerDevice => "per-device",
    }
}

fn describe(p: &Profile) -> String {
    let mut parts = Vec::new();
    for i in 0..4 {
        let v = p.tone.get(i);
        if v.abs() >= 0.05 {
            parts.push(format!("{} {v:+.1}", Tone::NAMES[i].to_lowercase()));
        }
    }
    let n = p.bands.iter().filter(|b| b.enabled).count();
    if n > 0 {
        parts.push(format!("{n} band{}", if n == 1 { "" } else { "s" }));
    }
    if parts.is_empty() { "flat".into() } else { parts.join(", ") }
}

fn chain_summary(state: &State, ch: &equinox::model::Chain) -> (String, Resolved) {
    let r = engine::resolve(state, ch);
    let mut s = ch
        .profile
        .and_then(|id| state.profile(id))
        .map(|p| p.name.clone())
        .unwrap_or_else(|| "Flat".into());
    if let Some(cor) = &ch.correction {
        s += &format!(" + {} ({:.0}%)", cor.name, ch.strength * 100.0);
    }
    (s, r)
}

fn status(c: &Ctx) -> Result<()> {
    let ctx = engine::Context::capture(&c.state, &c.devices);
    let (eff, active) = engine::effective(&c.state, &ctx);
    let apo = apo::detect();
    let default = c.devices.iter().find(|d| d.default);
    let input_mode = if c.state.input_auto { "auto" } else { "manual" };
    let targets: Vec<(String, Target)> = match c.state.mode {
        Mode::Auto => c
            .devices
            .iter()
            .filter(|d| d.active)
            .map(|d| (d.label(), Target::Device(d.id.clone())))
            .collect(),
        Mode::Global => vec![("All devices".into(), Target::Global)],
        Mode::PerDevice => {
            let mut v = vec![("Default (following)".to_string(), Target::Global)];
            v.extend(
                c.devices
                    .iter()
                    .filter(|d| d.active && eff.owns_chain(&Target::Device(d.id.clone())))
                    .map(|d| (d.label(), Target::Device(d.id.clone()))),
            );
            v
        }
    };
    let rules: Vec<String> = eff
        .rules
        .iter()
        .filter(|r| active.contains(&r.id))
        .map(|r| r.name.clone())
        .collect();
    c.print(
        || {
            let mut s = format!(
                "equinox  {}  ·  {} mode\n",
                if eff.bypass { "○ bypassed" } else { "● on" },
                mode_name(c.state.mode)
            );
            s += &match &apo {
                Some(a) if cfg!(not(windows)) => format!("{} · preset '{}' {}\n", a.version, equinox::easyeffects::current_name(), if a.hooked() { "loaded ✓" } else { "not written yet" }),
                None if cfg!(not(windows)) => "Easy Effects not found: install com.github.wwmm.easyeffects from Flathub\n".into(),
                Some(a) if a.hooked() => format!("Equalizer APO {} · loading equinox ✓\n", a.version),
                Some(a) => format!("Equalizer APO {} · NOT loading equinox (run `eqx apo hook`)\n", a.version),
                None => "Equalizer APO not installed: https://sourceforge.net/projects/equalizerapo/\n".into(),
            };
            if let Some(d) = default {
                s += &format!("Output: {}{}\n", d.label(), if d.apo || cfg!(not(windows)) { "" } else { "  (EQ not enabled there: `eqx apo enable default`)" });
            }
            s.push('\n');
            for (name, t) in &targets {
                let (desc, r) = chain_summary(&eff, eff.chain(t));
                let mark = match t {
                    Target::Device(id) if default.is_some_and(|d| &d.id == id) => "▸",
                    Target::Global if eff.mode == Mode::Global => "▸",
                    _ => " ",
                };
                let label=if c.state.mode==Mode::Auto{
                    eff.active_setup_for(t).and_then(|id|eff.setup(id)).map(|s|format!("{} · {desc}",s.name)).unwrap_or(desc)
                }else{desc};
                s += &format!("{mark} {name:<34} {label:<34} preamp {}\n", dsp::fmt_db(r.preamp));
            }
            if !rules.is_empty() {
                s += &format!("\nActive rules: {}\n", rules.join(", "));
            }
            let mics: Vec<&AudioDevice> = c
                .mics
                .iter()
                .filter(|d| d.active && (d.default || eff.mic(&d.id).is_some()))
                .collect();
            if c.state.input_auto || !mics.is_empty() {
                s += &format!("\nMicrophones  {input_mode}  {}\n", if eff.mic_bypass { "○ bypassed" } else { "● on" });
                for d in mics {
                    let t = Target::Mic(d.id.clone());
                    let (mut desc, r) = chain_summary(&eff, eff.chain(&t));
                    if c.state.input_auto && let Some(s) = eff.active_setup_for(&t).and_then(|id| eff.setup(id)) {
                        desc = format!("{} · {desc}", s.name);
                    }
                    s += &format!(
                        "{} {:<34} {desc:<34} preamp {}{}\n",
                        if d.default { "▸" } else { " " },
                        d.label(),
                        dsp::fmt_db(r.preamp),
                        if d.apo { "" } else { "  (EQ not enabled there)" }
                    );
                }
            }
            s
        },
        || {
            json!({
                "enabled": !eff.bypass,
                "mode": mode_name(c.state.mode),
                "apo": apo.as_ref().map(|a| json!({"version": a.version, "hooked": a.hooked(), "config": a.config})),
                "default_device": default.map(|d| json!({"id": d.id, "name": d.label(), "apo": d.apo})),
                "targets": targets.iter().map(|(n, t)| {
                    let ch = eff.chain(t);
                    let (desc, r) = chain_summary(&eff, ch);
                    json!({"name": n, "setup":eff.active_setup_for(t).and_then(|id|eff.setup(id)).map(|s|&s.name), "summary": desc, "profile": ch.profile, "correction": ch.correction.as_ref().map(|c| &c.name), "strength": ch.strength, "preamp": r.preamp, "peak": r.peak})
                }).collect::<Vec<_>>(),
                "active_rules": rules,
                "input_mode": input_mode,
                "microphones_enabled": !eff.mic_bypass,
                "microphones": c.mics.iter().filter(|d| d.active).map(|d| {
                    let target = Target::Mic(d.id.clone());
                    let setup = eff.active_setup_for(&target).and_then(|id| eff.setup(id)).map(|s| &s.name);
                    let ch = eff.chain(&target);
                    let (desc, r) = chain_summary(&eff, ch);
                    json!({"id": d.id, "name": d.label(), "default": d.default, "apo": d.apo, "setup": setup, "summary": desc, "profile": ch.profile, "correction": ch.correction.as_ref().map(|c| &c.name), "strength": ch.strength, "preamp": r.preamp})
                }).collect::<Vec<_>>(),
            })
        },
    );
    Ok(())
}

fn band(c: &mut Ctx, cmd: BandCmd, profile: &Option<String>, device: &Option<String>) -> Result<()> {
    if matches!(cmd, BandCmd::List) {
        let id = match profile {
            Some(name) => Some(c.find_profile(name)?),
            None => {
                let target = c.target(device, false)?;
                c.state.chain(&target).profile
            }
        };
        if let Some(p) = id.and_then(|id| c.state.profile(id)) {
            print_bands(c, p);
        } else {
            c.print(|| "Flat (no bands)".into(), || json!({"id": null, "name": "Flat", "bands": []}));
        }
        return Ok(());
    }
    let id = c.profile_arg(profile, device)?;
    let p = c.state.profile_mut(id).unwrap();
    let pick = |p: &Profile, i: usize| -> Result<usize> {
        if i == 0 || i > p.bands.len() {
            bail!("{} has {} band(s); use 1..={}", p.name, p.bands.len(), p.bands.len());
        }
        Ok(i - 1)
    };
    let kind = |s: &str| FilterKind::from_name(s).ok_or_else(|| anyhow!("unknown filter type '{s}' (pk, ls, hs, lp, hp, notch, bp)"));
    match cmd {
        BandCmd::List => {}
        BandCmd::Add { kind: k, freq, gain, q } => {
            let k = kind(&k)?;
            let mut b = Band::new(
                k,
                freq,
                gain.unwrap_or(0.0),
                q.unwrap_or(if k.has_gain() && k != FilterKind::Peak { 0.707 } else { 1.0 }),
            );
            b.clamp();
            p.bands.push(b);
        }
        BandCmd::Set {
            index,
            kind: k,
            freq,
            gain,
            q,
            on,
            off,
        } => {
            let i = pick(p, index)?;
            let b = &mut p.bands[i];
            if let Some(k) = k {
                b.kind = kind(&k)?;
            }
            if let Some(v) = freq {
                b.freq = v;
            }
            if let Some(v) = gain {
                b.gain = v;
            }
            if let Some(v) = q {
                b.q = v;
            }
            if on {
                b.enabled = true;
            }
            if off {
                b.enabled = false;
            }
            b.clamp();
        }
        BandCmd::Rm { index } => {
            let i = pick(p, index)?;
            p.bands.remove(i);
        }
        BandCmd::Clear => p.bands.clear(),
    }
    let p = c.state.profile(id).unwrap().clone();
    c.commit()?;
    print_bands(c, &p);
    Ok(())
}

fn print_bands(c: &Ctx, p: &Profile) {
    c.print(
        || {
            let mut s = format!("{}  ({})\n", p.name, describe(p));
            for (i, b) in p.bands.iter().enumerate() {
                s += &format!(
                    "{:>3}  {:<10} {:>9}  {:>8}  Q {:<5.2}{}\n",
                    i + 1,
                    b.kind.label(),
                    dsp::fmt_freq(b.freq),
                    if b.kind.has_gain() { dsp::fmt_db(b.gain) } else { "-".into() },
                    b.q,
                    if b.enabled { "" } else { "  off" }
                );
            }
            s
        },
        || serde_json::to_value(p).unwrap(),
    );
}

fn setup_cmd(c: &mut Ctx, cmd: SetupCmd) -> Result<()> {
    let mic = c.mic.is_some();
    match cmd {
        SetupCmd::Unassign { device } => {
            if (mic && !c.state.input_auto) || (!mic && c.state.mode != Mode::Auto) {
                bail!("Enable Auto for this device before unassigning its setup");
            }
            let t = c.target(&device, true)?;
            c.state.set_active_setup(&t, None);
            c.commit()?;
            c.print(
                || format!("{} will stay flat in Auto", c.target_name(&t)),
                || json!({"target":c.target_name(&t),"setup":null}),
            );
            Ok(())
        }
        SetupCmd::List { device } => {
            let t = c.target(&device, false)?;
            let active = c.state.active_setup_for(&t);
            let list: Vec<&equinox::model::Setup> = c.state.setups.iter().filter(|x| x.mic == mic).collect();
            c.print(
                || {
                    if list.is_empty() {
                        return "no setups saved".into();
                    }
                    list.iter()
                        .map(|x| {
                            let mark = if active == Some(x.id) { "*" } else { " " };
                            let corr = x
                                .chain
                                .correction
                                .as_ref()
                                .map(|cr| format!("  + {} ({:.0}%)", cr.name, x.chain.strength * 100.0))
                                .unwrap_or_default();
                            format!("{mark} {}{corr}", x.name)
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                },
                || {
                    json!(
                        list.iter()
                            .map(|x| json!({
                                "id": x.id,
                                "name": x.name,
                                "mic": x.mic,
                                "active": active == Some(x.id),
                                "correction": x.chain.correction.as_ref().map(|cr| &cr.name),
                                "strength": x.chain.strength,
                            }))
                            .collect::<Vec<_>>()
                    )
                },
            );
            Ok(())
        }
        SetupCmd::Use { setup, device } => {
            let t = c.target(&device, true)?;
            let id = c.find_setup(&setup)?;
            let name = c.state.setup(id).unwrap().name.clone();
            c.state.apply_setup(&t, id);
            if mic {
                c.state.mic_bypass = false;
            } else {
                c.state.bypass = false;
            }
            c.commit()?;
            c.print(
                || format!("setup '{name}' → {}", c.target_name(&t)),
                || json!({"setup": name, "id": id, "target": c.target_name(&t)}),
            );
            Ok(())
        }
        SetupCmd::New { name, device } => {
            let t = c.target(&device, true)?;
            let id = c.state.add_setup(&t, &name);
            let final_name = c.state.setup(id).unwrap().name.clone();
            c.commit()?;
            c.print(
                || format!("created setup '{final_name}'"),
                || json!({"setup": final_name, "id": id}),
            );
            Ok(())
        }
        SetupCmd::Duplicate { setup, device } => {
            let t = c.target(&device, true)?;
            let src = c.find_setup(&setup)?;
            let id = c
                .state
                .duplicate_setup(&t, src)
                .ok_or_else(|| anyhow!("couldn't duplicate setup"))?;
            let final_name = c.state.setup(id).unwrap().name.clone();
            c.commit()?;
            c.print(
                || format!("duplicated setup as '{final_name}'"),
                || json!({"setup": final_name, "id": id}),
            );
            Ok(())
        }
        SetupCmd::Rename { setup, name } => {
            let id = c.find_setup(&setup)?;
            let new = name.trim().to_string();
            let old = c.state.setup(id).unwrap().name.clone();
            c.state.rename_setup(id, &new).map_err(|e| anyhow!(e))?;
            c.commit()?;
            c.print(
                || format!("renamed setup '{old}' → '{new}'"),
                || json!({"id": id, "old": old, "name": new}),
            );
            Ok(())
        }
        SetupCmd::Rm { setup, device } => {
            let t = c.target(&device, false)?;
            let id = c.find_setup(&setup)?;
            let name = c.state.setup(id).unwrap().name.clone();
            c.state.remove_setup(&t, id);
            c.commit()?;
            c.print(|| format!("deleted setup '{name}'"), || json!({"deleted": name, "id": id}));
            Ok(())
        }
        SetupCmd::Import { file, device } => {
            let t = c.target(&device, true)?;
            let text = std::fs::read_to_string(&file).with_context(|| format!("reading {}", file.display()))?;
            let id = c.state.import_setup(&t, &text).map_err(|e| anyhow!(e))?;
            let name = c.state.setup(id).unwrap().name.clone();
            c.commit()?;
            c.print(
                || format!("imported setup '{name}' → {}", c.target_name(&t)),
                || json!({"setup": name, "id": id}),
            );
            Ok(())
        }
        SetupCmd::Export { setup, out } => {
            let id = c.find_setup(&setup)?;
            let json = c.state.export_setup(id).ok_or_else(|| anyhow!("couldn't export setup"))?;
            match out {
                Some(path) => {
                    std::fs::write(&path, &json).with_context(|| format!("writing {}", path.display()))?;
                    c.print(
                        || format!("exported setup to {}", path.display()),
                        || json!({"file": path.display().to_string()}),
                    );
                }
                None => println!("{json}"),
            }
            Ok(())
        }
    }
}

fn profile_cmd(c: &mut Ctx, cmd: ProfileCmd) -> Result<()> {
    let find = |s: &State, q: &str| s.find_profile(q).ok_or_else(|| anyhow!("no profile matches '{q}'"));
    let msg = match cmd {
        ProfileCmd::New { name } => {
            let id = c.state.new_id();
            let name = c.state.unique_name(&name);
            c.state.profiles.push(Profile {
                id,
                name: name.clone(),
                tone: Tone::default(),
                bands: vec![],
                mic: c.mic.is_some(),
                private: false,
            });
            format!("created '{name}'")
        }
        ProfileCmd::Copy { from, name } => {
            let src = c.state.profile(find(&c.state, &from)?).unwrap().clone();
            let id = c.state.new_id();
            let name = c.state.unique_name(&name.unwrap_or_else(|| format!("{} copy", src.name)));
            c.state.profiles.push(Profile {
                id,
                name: name.clone(),
                private: false,
                ..src
            });
            format!("copied to '{name}'")
        }
        ProfileCmd::Rename { profile, name } => {
            let id = find(&c.state, &profile)?;
            c.state.profile_mut(id).unwrap().name = name.clone();
            format!("renamed to '{name}'")
        }
        ProfileCmd::Rm { profile } => {
            let id = find(&c.state, &profile)?;
            let name = c.state.profile(id).unwrap().name.clone();
            c.state.delete_profile(id);
            format!("deleted '{name}'")
        }
        ProfileCmd::Restore => {
            let added = c.state.restore_starter_presets();
            if added.is_empty() {
                "all starter profiles are already there".to_string()
            } else {
                format!("restored {}", added.join(", "))
            }
        }
    };
    c.commit()?;
    c.print(|| msg.clone(), || json!({"ok": true, "message": msg}));
    Ok(())
}

fn autoeq_cmd(c: &mut Ctx, cmd: AutoEqCmd) -> Result<()> {
    match cmd {
        AutoEqCmd::Search { query, limit } => {
            let idx = autoeq::load_index(autoeq::CLI_MAX_AGE)?;
            let hits = autoeq::search(&idx, &query.join(" "), limit);
            c.print(
                || {
                    hits.iter()
                        .enumerate()
                        .map(|(i, e)| format!("{:>3}  {:<40} {}\n", i + 1, e.name, e.source_label()))
                        .collect()
                },
                || {
                    json!(
                        hits.iter()
                            .map(|e| json!({"name": e.name, "source": e.source, "rig": e.rig}))
                            .collect::<Vec<_>>()
                    )
                },
            );
            if hits.is_empty() && !c.json {
                eprintln!("no matches");
            }
            Ok(())
        }
        AutoEqCmd::Apply {
            query,
            pick,
            device,
            strength,
        } => {
            let idx = autoeq::load_index(autoeq::CLI_MAX_AGE)?;
            let q = query.join(" ");
            let hits = autoeq::search(&idx, &q, 50);
            let e = match pick {
                Some(n) => hits
                    .get(n.saturating_sub(1))
                    .ok_or_else(|| anyhow!("--pick {n}: only {} results", hits.len()))?,
                None => hits.first().ok_or_else(|| anyhow!("no AutoEq profile matches '{q}'"))?,
            };
            let cor = autoeq::fetch(e)?;
            let t = c.target(&device, true)?;
            let ch = c.state.chain_mut(&t);
            ch.correction = Some(cor.clone());
            if let Some(s) = strength {
                ch.strength = (s / 100.0).clamp(0.0, 1.5);
            }
            c.commit()?;
            c.print(
                || {
                    format!(
                        "{} ({}) → {}, {} filters",
                        cor.name,
                        e.source_label(),
                        c.target_name(&t),
                        cor.filters.len()
                    )
                },
                || json!({"name": cor.name, "source": cor.source, "filters": cor.filters.len(), "target": c.target_name(&t)}),
            );
            Ok(())
        }
        AutoEqCmd::Clear { device } => {
            let t = c.target(&device, true)?;
            c.state.chain_mut(&t).correction = None;
            c.commit()?;
            c.print(|| format!("correction removed from {}", c.target_name(&t)), || json!({"ok": true}));
            Ok(())
        }
        AutoEqCmd::Suggest => {
            let idx = autoeq::load_index(autoeq::CLI_MAX_AGE)?;
            let found: Vec<(String, String)> = c
                .devices
                .iter()
                .filter_map(|d| autoeq::suggest(&idx, &d.label()).map(|e| (d.label(), format!("{} ({})", e.name, e.source_label()))))
                .collect();
            c.print(
                || {
                    if found.is_empty() {
                        "no headphone models recognised in device names".into()
                    } else {
                        found.iter().map(|(d, e)| format!("{d}  →  {e}\n")).collect()
                    }
                },
                || json!(found.iter().map(|(d, e)| json!({"device": d, "match": e})).collect::<Vec<_>>()),
            );
            Ok(())
        }
        AutoEqCmd::Refresh => {
            let n = autoeq::load_index(std::time::Duration::ZERO)?.len();
            c.print(|| format!("AutoEq index: {n} profiles"), || json!({"profiles": n}));
            Ok(())
        }
    }
}

#[cfg(windows)]
fn mic_cmd(c: &mut Ctx, cmd: MicCmd) -> Result<()> {
    // The microphone a subcommand is about: -d, else --mic, else the default input.
    let which = |c: &Ctx, device: Option<String>| device.or(c.mic.clone()).unwrap_or_else(|| "default".into());
    match cmd {
        MicCmd::List => {
            c.print(
                || {
                    let mut s = String::new();
                    for d in &c.mics {
                        s += &format!(
                            "{} {:<46} {:<9} {} {}\n",
                            if d.default { "▸" } else { " " },
                            d.label(),
                            if d.active { "active" } else { "unplugged" },
                            if d.apo { "APO ✓" } else { "APO ✗" },
                            d.id
                        );
                    }
                    if s.is_empty() { "no microphones found".into() } else { s }
                },
                || {
                    json!(
                        c.mics
                            .iter()
                            .map(|d| json!({"id": d.id, "name": d.label(), "active": d.active, "default": d.default, "apo": d.apo}))
                            .collect::<Vec<_>>()
                    )
                },
            );
            Ok(())
        }
        MicCmd::Search { query, limit } => {
            let lib = miclib::load(autoeq::CLI_MAX_AGE);
            let hits = miclib::search(&lib, &query.join(" "), limit);
            c.print(
                || {
                    hits.iter()
                        .enumerate()
                        .map(|(i, m)| format!("{:>3}  {:<36} {}\n", i + 1, m.name, m.kind))
                        .collect()
                },
                || {
                    json!(
                        hits.iter()
                            .map(|m| json!({"name": m.name, "type": m.kind, "generic": m.generic, "note": m.note}))
                            .collect::<Vec<_>>()
                    )
                },
            );
            if hits.is_empty() && !c.json {
                eprintln!("no matches (try `eqx mic search generic` for a starting point)");
            }
            Ok(())
        }
        MicCmd::Apply {
            query,
            pick,
            device,
            strength,
        } => {
            let lib = miclib::load(autoeq::CLI_MAX_AGE);
            let q = query.join(" ");
            if q.trim().is_empty() {
                bail!("name the microphone model, e.g. `eqx mic apply sm7b` (see `eqx mic search`)");
            }
            let hits = miclib::search(&lib, &q, 50);
            let m = match pick {
                Some(n) => hits
                    .get(n.saturating_sub(1))
                    .ok_or_else(|| anyhow!("--pick {n}: only {} results", hits.len()))?,
                None => hits.first().ok_or_else(|| anyhow!("no microphone in the library matches '{q}'"))?,
            };
            let cor = m.correction();
            let t = c.mic_target(&which(c, device), true)?;
            let ch = c.state.chain_mut(&t);
            ch.correction = Some(cor.clone());
            if let Some(s) = strength {
                ch.strength = (s / 100.0).clamp(0.0, 1.5);
            }
            c.commit()?;
            c.print(
                || format!("{} ({}) → {}, {} filters", cor.name, m.kind, c.target_name(&t), cor.filters.len()),
                || json!({"name": cor.name, "source": cor.source, "filters": cor.filters.len(), "target": c.target_name(&t)}),
            );
            Ok(())
        }
        MicCmd::Clear { device } => {
            let t = c.mic_target(&which(c, device), true)?;
            c.state.chain_mut(&t).correction = None;
            c.commit()?;
            c.print(|| format!("correction removed from {}", c.target_name(&t)), || json!({"ok": true}));
            Ok(())
        }
        MicCmd::Suggest => {
            let lib = miclib::load(autoeq::CLI_MAX_AGE);
            let found: Vec<(String, String)> = c
                .mics
                .iter()
                .filter_map(|d| miclib::suggest(&lib, &d.label()).map(|m| (d.label(), m.name.clone())))
                .collect();
            c.print(
                || {
                    if found.is_empty() {
                        "no microphone models recognised in device names (XLR microphones show up as their interface: search by model)"
                            .into()
                    } else {
                        found.iter().map(|(d, m)| format!("{d}  →  {m}\n")).collect()
                    }
                },
                || json!(found.iter().map(|(d, m)| json!({"device": d, "match": m})).collect::<Vec<_>>()),
            );
            Ok(())
        }
        MicCmd::Refresh => {
            let fresh = miclib::refresh();
            let lib = miclib::cached();
            if let Err(e) = &fresh {
                eprintln!("warning: {e:#}; using the saved list");
            }
            c.print(
                || format!("microphone library: {} microphones, updated {}", lib.mics.len(), lib.updated),
                || json!({"microphones": lib.mics.len(), "updated": lib.updated, "online": fresh.is_ok()}),
            );
            Ok(())
        }
        MicCmd::Fix { device } => {
            let t = c.mic_target(&which(c, device), false)?;
            let Target::Mic(id) = &t else { unreachable!() };
            let pack = equinox::enhance::pack_name(id, true);
            let changed = equinox::enhance::fix(id, true).map_err(|e| anyhow!(e))?;
            c.print(
                || {
                    if changed {
                        format!(
                            "{pack} was replacing the EQ on {}; switched it to its own effects",
                            c.target_name(&t)
                        )
                    } else {
                        format!("nothing in the way on {}", c.target_name(&t))
                    }
                },
                || json!({"changed": changed}),
            );
            Ok(())
        }
        MicCmd::Check { device, seconds } => {
            let t = c.mic_target(&which(c, device), false)?;
            let Target::Mic(id) = &t else { unreachable!() };
            eprintln!("Listening to {} for {seconds:.0} s…", c.target_name(&t));
            let check = equinox::miccheck::run_for(&c.state, id, seconds).map_err(|e| anyhow!(e))?;
            let verdict = match check.applied() {
                Some(true) => "The EQ is reaching this microphone.".to_string(),
                Some(false) if equinox::enhance::overridden(id, true) => format!(
                    "The EQ is NOT reaching this microphone: {} is running in its place. `eqx mic fix` switches it off.",
                    equinox::enhance::pack_name(id, true)
                ),
                Some(false) if !c.mics.iter().any(|d| &d.id == id && d.apo) => {
                    "The EQ is NOT reaching this microphone: EQ isn't enabled on it (`eqx apo enable --mic default`).".to_string()
                }
                Some(false) => "The EQ is NOT reaching this microphone: its signal doesn't follow the EQ.".to_string(),
                None => "The EQ is too close to flat right now to tell; pick a preset and run this again.".to_string(),
            };
            c.print(
                || {
                    let mut s = String::from("    band   measured   expected\n");
                    for (f, m, e) in &check.bands {
                        s += &format!("{:>8}  {:>8}   {:>8}\n", dsp::fmt_freq(*f), dsp::fmt_db(*m), dsp::fmt_db(*e));
                    }
                    s + "\n" + &verdict
                },
                || json!({"applied": check.applied(), "measured": check.measured, "expected": check.expected, "bands": check.bands.iter().map(|(f, m, e)| json!({"hz": f, "measured": m, "expected": e})).collect::<Vec<_>>()}),
            );
            Ok(())
        }
        MicCmd::Monitor { device, volume, seconds } => {
            let t = c.mic_target(&which(c, device), false)?;
            let Target::Mic(id) = &t else { unreachable!() };
            let out = c
                .devices
                .iter()
                .find(|d| d.default)
                .map(|d| d.label())
                .unwrap_or_else(|| "the default output".into());
            let mon = equinox::monitor::Monitor::start(id, (volume / 100.0).clamp(0.0, 2.0));
            eprintln!("Playing {} through {out}. Use headphones, or it will feed back.", c.target_name(&t));
            match seconds {
                Some(s) => std::thread::sleep(std::time::Duration::from_secs_f32(s.clamp(0.1, 3600.0))),
                None => {
                    eprintln!("Press Enter to stop.");
                    let _ = std::io::stdin().read_line(&mut String::new());
                }
            }
            let (frames, err) = (mon.frames(), mon.error());
            drop(mon);
            if let Some(e) = err {
                bail!(e);
            }
            c.print(|| "stopped".into(), || json!({"frames": frames}));
            Ok(())
        }
    }
}

#[cfg(windows)]
fn find_rule(s: &State, q: &str) -> Result<usize> {
    let q = q.to_lowercase();
    s.rules
        .iter()
        .position(|r| r.id.to_string() == q || r.name.to_lowercase() == q)
        .or_else(|| s.rules.iter().position(|r| r.name.to_lowercase().contains(&q)))
        .ok_or_else(|| anyhow!("no rule matches '{q}'"))
}

#[cfg(windows)]
fn rules_cmd(c: &mut Ctx, cmd: RuleCmd) -> Result<()> {
    match cmd {
        RuleCmd::List => {
            let ctx = engine::Context::capture(&c.state, &c.devices);
            let (_, active) = engine::effective(&c.state, &ctx);
            c.print(
                || {
                    if c.state.rules.is_empty() {
                        return "no rules yet (add them in the app's Automation tab)".into();
                    }
                    c.state
                        .rules
                        .iter()
                        .map(|r| {
                            format!(
                                "{} {:>3}  {:<22} {}{}\n",
                                if active.contains(&r.id) { "●" } else { " " },
                                r.id,
                                r.name,
                                rule_text(&c.state, &c.devices, r),
                                if r.enabled { "" } else { "  (disabled)" }
                            )
                        })
                        .collect()
                },
                || serde_json::to_value(&c.state.rules).unwrap(),
            );
            Ok(())
        }
        RuleCmd::Enable { rule } => set_rule(c, &rule, Some(true)),
        RuleCmd::Disable { rule } => set_rule(c, &rule, Some(false)),
        RuleCmd::Rm { rule } => set_rule(c, &rule, None),
    }
}

#[cfg(windows)]
fn set_rule(c: &mut Ctx, rule: &str, enable: Option<bool>) -> Result<()> {
    let i = find_rule(&c.state, rule)?;
    let name = c.state.rules[i].name.clone();
    match enable {
        Some(on) => c.state.rules[i].enabled = on,
        None => {
            c.state.rules.remove(i);
        }
    }
    c.commit()?;
    let msg = match enable {
        Some(true) => format!("enabled '{name}'"),
        Some(false) => format!("disabled '{name}'"),
        None => format!("removed '{name}'"),
    };
    c.print(|| msg.clone(), || json!({"ok": true}));
    Ok(())
}

pub fn rule_text(s: &State, devices: &[AudioDevice], r: &equinox::model::Rule) -> String {
    let dev_name = |id: &str| {
        devices
            .iter()
            .find(|d| d.id == id)
            .map(|d| d.label())
            .or_else(|| s.device(id).or(s.mic(id)).map(|d| d.name.clone()))
            .unwrap_or_else(|| id.to_string())
    };
    let when = match &r.trigger {
        Trigger::DefaultDevice { device } => format!("when output is {}", dev_name(device)),
        Trigger::TimeRange { start, end } => format!("from {start} to {end}"),
        Trigger::AppRunning { exe } => format!("while {exe} runs"),
    };
    let target = |t: &Target| match t {
        Target::Global => "all devices".to_string(),
        Target::Device(id) | Target::Mic(id) => dev_name(id),
    };
    let what = match &r.action {
        Action::UseSetup { target: t, setup } => {
            format!(
                "use setup {} on {}",
                s.setup(*setup).map(|x| x.name.as_str()).unwrap_or("?"),
                target(t)
            )
        }
        Action::UseProfile { target: t, profile } => {
            format!(
                "use {} on {}",
                s.profile(*profile).map(|p| p.name.as_str()).unwrap_or("?"),
                target(t)
            )
        }
        Action::Bypass { on } => (if *on { "bypass EQ" } else { "force EQ on" }).into(),
        Action::Strength { target: t, value } => format!("correction {:.0}% on {}", value * 100.0, target(t)),
    };
    format!("{when}: {what}")
}

#[cfg(windows)]
fn apo_cmd(c: &mut Ctx, cmd: ApoCmd) -> Result<()> {
    if let ApoCmd::Install = cmd {
        if apo::detect().is_some() {
            println!("Equalizer APO is already installed");
            return Ok(());
        }
        eprintln!("Downloading Equalizer APO…");
        let path = equinox::apo_setup::download_equalizer_apo().map_err(|e| anyhow!(e))?;
        eprintln!("Approve the Windows prompt; installing…");
        let dev: Vec<String> = c.devices.iter().filter(|d| d.default && d.active).map(|d| d.id.clone()).collect();
        let rep = equinox::apo_setup::run_elevated(&dev, &[], Some(&path))?;
        if let Some(e) = rep.error {
            bail!(e);
        }
        if !rep.installed_any(&dev) {
            bail!(
                "Equalizer APO installed, but no default output was enabled. Existing configuration preserved. Try 'eqx apo enable default'."
            );
        }
        let a = apo::detect().context("Cannot locate the installed Equalizer APO")?;
        if !a.hooked() {
            a.take_control().context("pointing Equalizer APO at equinox")?;
        }
        c.commit()?;
        println!("Equalizer APO installed and EQ enabled on the default output");
        return Ok(());
    }
    let a = apo::detect()
        .ok_or_else(|| anyhow!("Equalizer APO isn't installed. Get it from https://sourceforge.net/projects/equalizerapo/"))?;
    match cmd {
        ApoCmd::Status => {
            let foreign = a.foreign_lines();
            let on: Vec<&AudioDevice> = c.devices.iter().chain(&c.mics).filter(|d| d.apo).collect();
            c.print(
                || {
                    let mut s = format!("Equalizer APO {}  ({})\n", a.version, a.install.display());
                    s += &format!("config: {}\n", a.config.display());
                    s += &format!("loading equinox: {}\n", if a.hooked() { "yes" } else { "no (`eqx apo hook`)" });
                    if !foreign.is_empty() {
                        s += &format!("other config lines also active (they stack with equinox): {}\n", foreign.join(" | "));
                    }
                    s += &format!(
                        "\"Equinox\" in Sound settings: {}\n",
                        match equinox::effectpack::status() {
                            equinox::effectpack::Status::Installed => "installed".to_string(),
                            equinox::effectpack::Status::Missing => "not installed (`eqx apo pack`)".to_string(),
                            equinox::effectpack::Status::Unsupported(why) => format!("not available: {why}"),
                        }
                    );
                    s += &format!(
                        "installed on: {}\n",
                        if on.is_empty() { "no current device (`eqx apo enable <device>`)".to_string() } else { on.iter().map(|d| d.label()).collect::<Vec<_>>().join(", ") }
                    );
                    s
                },
                || json!({"version": a.version, "hooked": a.hooked(), "config": a.config, "foreign": foreign, "devices": on.iter().map(|d| &d.id).collect::<Vec<_>>()}),
            );
        }
        ApoCmd::Hook => {
            a.take_control().context("writing config.txt")?;
            c.commit()?;
            println!("Equalizer APO now loads equinox (old config.txt backed up)");
        }
        ApoCmd::Release => {
            a.release().context("restoring config.txt")?;
            println!("restored your previous Equalizer APO config");
        }
        // Handled before Equalizer APO is required.
        ApoCmd::Install => {}
        ApoCmd::Selector => {
            if !sys::run_elevated(&a.device_selector()) {
                bail!("couldn't start {}", a.device_selector().display());
            }
        }
        ApoCmd::Enable { devices } | ApoCmd::Disable { devices } if devices.is_empty() && c.mic.is_none() => {
            let _ = devices;
            bail!("name the device(s), e.g. `eqx apo enable default` (see `eqx devices`)");
        }
        ApoCmd::Enable { devices: names } => apo_setup_cmd(c, &names, true)?,
        ApoCmd::Pack => {
            let mut mics: Vec<String> = c.mics.iter().filter(|d| d.active && d.apo).map(|d| d.id.clone()).collect();
            if mics.is_empty() {
                mics.extend(c.mics.iter().filter(|d| d.active && d.default).map(|d| d.id.clone()).take(1));
            }
            eprintln!("Approve the Windows prompt; sound restarts for a moment…");
            let rep = equinox::apo_setup::run_elevated_pack(&mics)?;
            if let Some(e) = &rep.error {
                bail!("{e}");
            }
            if rep.installed_any(&mics) && !a.hooked() {
                a.take_control().context("pointing Equalizer APO at equinox")?;
            }
            c.commit()?;
            if let Some(e) = &rep.pack_error {
                bail!("\"Equinox\" couldn't be added to Sound settings: {e}");
            }
            c.print(
                || {
                    let mut s = String::from("\"Equinox\" is in Sound settings: Sound > your microphone > Audio enhancements.\n");
                    for d in rep.devices.iter().filter(|d| !d.note.is_empty()) {
                        let name = c
                            .mics
                            .iter()
                            .find(|x| x.id == d.guid)
                            .map(|x| x.label())
                            .unwrap_or_else(|| d.guid.clone());
                        s += &format!("{name}: {}\n", d.note);
                    }
                    s
                },
                || serde_json::to_value(&rep).unwrap(),
            );
        }
        ApoCmd::Disable { devices: names } => apo_setup_cmd(c, &names, false)?,
    }
    Ok(())
}

#[cfg(windows)]
fn apo_setup_cmd(c: &mut Ctx, names: &[String], enable: bool) -> Result<()> {
    // Outputs first, then microphones ("default" is the default output; --mic picks a microphone).
    let mut ids = Vec::new();
    if let Some(m) = &c.mic {
        let d = devices::find(&c.mics, m).ok_or_else(|| anyhow!("no microphone matches '{m}' (see `eqx mic list`)"))?;
        ids.push(d.id.clone());
    }
    for n in names {
        let d = devices::find(&c.devices, n)
            .or_else(|| devices::find(&c.mics, n))
            .ok_or_else(|| anyhow!("no output or microphone matches '{n}' (see `eqx devices`, `eqx mic list`)"))?;
        ids.push(d.id.clone());
    }
    eprintln!("Approve the Windows prompt; sound restarts for a moment…");
    let (install, remove) = if enable { (ids, vec![]) } else { (vec![], ids) };
    let rep = equinox::apo_setup::run_elevated(&install, &remove, None)?;
    if let Some(e) = &rep.error {
        bail!("{e}");
    }
    if rep.installed_any(&install)
        && let Some(a) = apo::detect()
        && !a.hooked()
    {
        a.take_control().context("pointing Equalizer APO at equinox")?;
    }
    c.commit()?;
    c.print(
        || {
            let mut s = String::new();
            for d in &rep.devices {
                let name = c
                    .devices
                    .iter()
                    .chain(&c.mics)
                    .find(|x| x.id == d.guid)
                    .map(|x| x.label())
                    .unwrap_or_else(|| d.guid.clone());
                let mark = match (d.installed, d.verified) {
                    (_, Some(true)) => "✓",
                    (false, _) if d.message == "removed" => "−",
                    (_, Some(false)) => "!",
                    _ if d.message.starts_with("couldn't") => "✕",
                    _ => "·",
                };
                let mode = d.mode.map(|m| format!(" ({})", m.label())).unwrap_or_default();
                s += &format!(
                    "{mark} {name}: {}{mode}
",
                    d.message
                );
            }
            if let Some(e) = &rep.error {
                s += &format!(
                    "error: {e}
"
                );
            }
            if rep.reboot_suggested {
                s += "Restart Windows when convenient to make sure everything is picked up.
";
            }
            s
        },
        || serde_json::to_value(&rep).unwrap(),
    );
    Ok(())
}

/// Response drawn with braille-free ASCII so it works in any console font.
fn ascii_curve(r: &Resolved) -> String {
    const W: usize = 64;
    const H: usize = 15;
    let freqs = dsp::log_freqs(W, dsp::F_MIN, dsp::F_MAX);
    let db = dsp::response(&r.all(), &r.graphic, &freqs);
    let span = db.iter().fold(6.0f32, |m, v| m.max(v.abs())).ceil();
    let row = |v: f32| (((span - v) / (2.0 * span)) * (H - 1) as f32).round().clamp(0.0, (H - 1) as f32) as usize;
    let zero = row(0.0);
    let mut grid = vec![vec![' '; W]; H];
    grid[zero].fill('·');
    for (x, &v) in db.iter().enumerate() {
        let y = row(v);
        grid[y][x] = '●';
        // Fill toward zero for a readable shape.
        let (a, b) = if y < zero { (y + 1, zero) } else { (zero + 1, y) };
        // A point on the zero line has nothing to fill (and `a` is past `b`).
        for line in grid.get_mut(a..b).into_iter().flatten() {
            if line[x] == ' ' {
                line[x] = '│';
            }
        }
    }
    let mut s = String::new();
    for (i, line) in grid.iter().enumerate() {
        let label = if i == 0 {
            format!("{:+3.0} dB", span)
        } else if i == zero {
            "  0 dB".into()
        } else if i == H - 1 {
            format!("{:+3.0} dB", -span)
        } else {
            String::new()
        };
        s += &format!("{label:>7} {}\n", line.iter().collect::<String>());
    }
    let mut axis = vec![' '; W + 4];
    for (f, l) in [
        (20.0, "20"),
        (50.0, "50"),
        (100.0, "100"),
        (200.0, "200"),
        (500.0, "500"),
        (1e3, "1k"),
        (2e3, "2k"),
        (5e3, "5k"),
        (1e4, "10k"),
        (2e4, "20k"),
    ] {
        let x = ((f as f32 / dsp::F_MIN).ln() / (dsp::F_MAX / dsp::F_MIN).ln() * (W - 1) as f32).round() as usize;
        let start = x.saturating_sub(l.len() / 2).min(W + 4 - l.len());
        for (i, ch) in l.chars().enumerate() {
            axis[start + i] = ch;
        }
    }
    s += &format!("        {}\n", axis.iter().collect::<String>().trim_end());
    s += &format!("        preamp {}   peak {}\n", dsp::fmt_db(r.preamp), dsp::fmt_db(r.peak));
    s
}
