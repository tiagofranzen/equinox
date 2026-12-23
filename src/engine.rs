//! State -> Equalizer APO config. Rules are evaluated here as temporary
//! overrides, so the GUI, the CLI and the tray agent all render the same text.

use std::collections::HashSet;

use crate::apo::{self, Apo};
use crate::devices::AudioDevice;
use crate::dsp;
use crate::eqtext;
use crate::model::{Action, Band, Chain, Mode, Rule, State, Target, Trigger};

/// The live facts rules are checked against.
#[derive(Clone, Debug, Default)]
pub struct Context {
    pub default_device: Option<String>,
    pub processes: HashSet<String>,
    pub minutes: u32,
}

impl Context {
    /// Only snapshots processes when a rule needs them.
    pub fn capture(state: &State, devices: &[AudioDevice]) -> Context {
        let needs_procs = state
            .rules
            .iter()
            .any(|r| r.enabled && matches!(r.trigger, Trigger::AppRunning { .. }));
        Context {
            default_device: crate::devices::current_output(devices).map(|d| d.id.clone()),
            processes: if needs_procs { crate::sys::processes() } else { HashSet::new() },
            minutes: crate::sys::local_minutes(),
        }
    }
}

pub fn parse_hhmm(s: &str) -> Option<u32> {
    let (h, m) = s.trim().split_once(':')?;
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

pub fn rule_active(rule: &Rule, ctx: &Context) -> bool {
    match &rule.trigger {
        Trigger::DefaultDevice { device } => ctx.default_device.as_deref().is_some_and(|d| d.eq_ignore_ascii_case(device)),
        Trigger::TimeRange { start, end } => match (parse_hhmm(start), parse_hhmm(end)) {
            (Some(s), Some(e)) if s <= e => (s..e).contains(&ctx.minutes),
            (Some(s), Some(e)) => ctx.minutes >= s || ctx.minutes < e,
            _ => false,
        },
        Trigger::AppRunning { exe } => {
            let exe = exe.trim().to_lowercase();
            let exe = if exe.ends_with(".exe") { exe } else { format!("{exe}.exe") };
            ctx.processes.contains(&exe)
        }
    }
}

/// Keep broken rules editable, but never report or apply an unusable action.
/// Older templates could reference a private output profile, which remains
/// valid as long as it exists.
pub fn action_issue(state: &State, action: &Action) -> Option<&'static str> {
    let target = match action {
        Action::UseSetup { setup, target } => {
            if state.setup(*setup).is_none_or(|s| s.mic) {
                return Some("Choose an output setup or change the action.");
            }
            target
        }
        Action::UseProfile { profile, target } => {
            if state.profile(*profile).is_none_or(|p| p.mic) {
                return Some("Choose an output profile or change the action.");
            }
            target
        }
        Action::Strength { target, .. } => target,
        Action::Bypass { .. } => return None,
    };
    match target {
        Target::Mic(_) => Some("Select an output. Rules cannot target microphones."),
        Target::Device(id) if id.trim().is_empty() => Some("Select an output for this action."),
        _ => None,
    }
}

fn applies(state: &State, rule: &Rule, ctx: &Context) -> bool {
    if !rule.enabled || !rule_active(rule, ctx) || action_issue(state, &rule.action).is_some() {
        return false;
    }
    if state.mode == Mode::Auto && ctx.default_device.is_none() {
        return !matches!(
            &rule.action,
            Action::UseSetup {
                target: Target::Global,
                ..
            } | Action::UseProfile {
                target: Target::Global,
                ..
            } | Action::Strength {
                target: Target::Global,
                ..
            }
        );
    }
    true
}

/// State with every active rule applied in order (later rules win), plus their ids.
pub fn effective(state: &State, ctx: &Context) -> (State, Vec<u64>) {
    let mut s = state.clone();
    // Resolve links into independent working chains before applying rules.
    // Even if two outputs share a setup, a temporary override of one endpoint
    // must not change its sibling or the underlying saved setup.
    if state.mode == Mode::Auto {
        s.mode = Mode::PerDevice;
        s.global = Chain::FLAT;
        s.active_setup = None;
        s.devices.clear();
        for link in &state.auto_outputs {
            let d = s.device_mut(&link.id, &link.name);
            d.follow_global = false;
            d.chain = state.chain(&Target::Device(link.id.clone())).clone();
            d.active_setup = link.setup;
        }
    }
    let mut active = Vec::new();
    for r in state.rules.iter().filter(|r| applies(state, r, ctx)) {
        let action_target = match &r.action {
            Action::UseSetup { target, .. } | Action::UseProfile { target, .. } | Action::Strength { target, .. } => Some(target),
            Action::Bypass { .. } => None,
        };
        let current;
        let target = if state.mode == Mode::Auto && action_target == Some(&Target::Global) {
            let Some(id) = &ctx.default_device else {
                continue;
            };
            current = Target::Device(id.clone());
            &current
        } else {
            action_target.unwrap_or(&Target::Global)
        };
        if state.mode == Mode::Auto
            && let Target::Device(id) = target
        {
            s.device_mut(id, "").follow_global = false;
        }
        active.push(r.id);
        match &r.action {
            Action::UseSetup { setup, .. } => {
                if let Some(x) = s.setups.iter().find(|x| x.id == *setup && !x.mic).cloned() {
                    *s.chain_mut(target) = x.chain;
                    if state.mode == Mode::Auto
                        && let Target::Device(id) = target
                    {
                        s.device_mut(id, "").active_setup = Some(*setup);
                    } else {
                        s.set_active_setup(target, Some(*setup));
                    }
                }
            }
            Action::UseProfile { profile, .. } => {
                if s.profile(*profile).is_some() {
                    s.chain_mut(target).profile = Some(*profile);
                }
            }
            Action::Bypass { on } => s.bypass = *on,
            Action::Strength { value, .. } => s.chain_mut(target).strength = value.clamp(0.0, 1.5),
        }
    }
    (s, active)
}

/// What a chain is called: its profile and/or correction, e.g. "Warm + SoloCast".
pub fn eq_name(state: &State, chain: &Chain) -> Option<String> {
    let profile = chain
        .profile
        .and_then(|id| state.profiles.iter().find(|p| p.id == id))
        .map(|p| p.name.trim().to_string());
    let correction = chain.correction.as_ref().map(|c| c.name.trim().to_string());
    let parts: Vec<String> = profile.into_iter().chain(correction).filter(|s| !s.is_empty()).collect();
    (!parts.is_empty()).then(|| parts.join(" + "))
}

/// A chain flattened to filters, with its preamp worked out.
#[derive(Clone, Debug, Default)]
pub struct Resolved {
    pub correction: Vec<Band>,
    pub graphic: Vec<(f32, f32)>,
    pub profile: Vec<Band>,
    pub preamp: f32,
    /// Highest boost of the combined curve, before preamp.
    pub peak: f32,
    pub balance: f32,
}

impl Resolved {
    pub fn all(&self) -> Vec<Band> {
        self.correction.iter().chain(&self.profile).cloned().collect()
    }

    /// Positive when the output can clip.
    pub fn clip_margin(&self) -> f32 {
        self.peak + self.preamp
    }
}

pub fn resolve(state: &State, chain: &Chain) -> Resolved {
    let (correction, graphic) = chain.correction.as_ref().map(|c| c.scaled(chain.strength)).unwrap_or_default();
    let profile = chain
        .profile
        .and_then(|id| state.profile(id))
        .map(|p| p.filters())
        .unwrap_or_default();
    let all: Vec<Band> = correction.iter().chain(&profile).cloned().collect();
    let peak = dsp::peak_db(&all, &graphic);
    let preamp = if chain.auto_preamp {
        dsp::preamp_for_peak(peak, state.settings.headroom)
    } else {
        chain.preamp
    };
    Resolved {
        correction,
        graphic,
        profile,
        preamp,
        peak,
        balance: chain.balance,
    }
}

/// The config has two halves. Equalizer APO loads the same file for outputs
/// and for microphones and tells them apart by stage: outputs run `post-mix`
/// (its default for them), microphones `capture`. Each microphone also gets
/// its own `Device:` line. `devices` are the outputs (microphones are
/// addressed by the GUIDs saved in the state, plugged in or not).
///
/// Equalizer APO checks `Device:` before `Stage:`, and hides every line after
/// a `Device:` that doesn't match. So the microphone half starts with
/// `Device: all`: without it, the `Stage: capture` line would be invisible to
/// any endpoint the last output section didn't name.
pub fn render(state: &State, devices: &[AudioDevice]) -> String {
    let mut s = String::from("# Written by equinox. Changes here are overwritten: use the app or `eqx`.\n");
    s.push_str("\n# Outputs\nStage: post-mix\n");
    if state.bypass {
        s.push_str("# Bypassed\n");
    }
    match state.mode {
        Mode::Global => emit(&mut s, state, &state.global, state.bypass),
        Mode::PerDevice | Mode::Auto => {
            // Devices with their own chain get a section each; the rest share one.
            let (own, follow): (Vec<&AudioDevice>, Vec<&AudioDevice>) =
                devices.iter().partition(|d| state.owns_chain(&Target::Device(d.id.clone())));
            for d in own {
                s.push_str(&format!("\n# {}\nDevice: {}\n", d.label(), d.id));
                emit(&mut s, state, state.chain(&Target::Device(d.id.clone())), state.bypass);
            }
            if !follow.is_empty() {
                let ids: Vec<&str> = follow.iter().map(|d| d.id.as_str()).collect();
                s.push_str(&format!("\n# Every other device\nDevice: {}\n", ids.join("; ")));
                emit(&mut s, state, &state.global, state.bypass);
            }
        }
    }

    let mut mics = String::new();
    for m in &state.mics {
        let mut body = String::new();
        emit(&mut body, state, state.chain(&Target::Mic(m.id.clone())), state.mic_bypass);
        if !body.is_empty() {
            let name = if m.name.is_empty() { "Microphone" } else { &m.name };
            mics.push_str(&format!("\n# {name}\nDevice: {}\n{body}", m.id));
        }
    }
    if !mics.is_empty() {
        s.push_str("\n# Microphones\nDevice: all\nStage: capture\n");
        if state.mic_bypass {
            s.push_str("# Bypassed\n");
        }
        s.push_str(&mics);
    }
    s
}

fn emit(s: &mut String, state: &State, chain: &Chain, bypass: bool) {
    let r = resolve(state, chain);
    if bypass {
        // Level-matched bypass keeps the gain change so A/B isn't won by loudness.
        if state.settings.level_matched_bypass && r.preamp.abs() >= 0.05 {
            s.push_str(&format!("Preamp: {:.1} dB\n", r.preamp));
        }
        return;
    }
    if r.preamp.abs() >= 0.05 {
        s.push_str(&format!("Preamp: {:.1} dB\n", r.preamp));
    }
    if r.balance.abs() >= 0.05 {
        let (side, cut) = if r.balance > 0.0 { ("L", r.balance) } else { ("R", -r.balance) };
        s.push_str(&format!("Channel: {side}\nPreamp: {:.1} dB\nChannel: all\n", -cut));
    }
    for b in r.correction.iter().chain(&r.profile) {
        s.push_str(&format!("Filter: {}\n", eqtext::filter_body(b)));
    }
    if !r.graphic.is_empty() {
        s.push_str(&eqtext::graphic_line(&r.graphic));
        s.push('\n');
    }
}

#[derive(Debug, Default)]
pub struct Report {
    pub apo: Option<Apo>,
    pub hooked: bool,
    pub written: bool,
    pub active_rules: Vec<u64>,
    pub error: Option<String>,
}

/// Evaluate rules, render and write the Equalizer APO file (only if it changed).
pub fn apply(state: &State, devices: &[AudioDevice], ctx: &Context) -> Report {
    let (eff, active_rules) = effective(state, ctx);
    apply_effective(&eff, devices, active_rules)
}

/// Detect external changes without re-rendering every chain on an idle tick.
pub type ConfigStamp = Option<(Option<std::time::SystemTime>, Option<std::time::SystemTime>)>;

pub fn config_stamp() -> ConfigStamp {
    let a = apo::detect()?;
    let stamp = |path| std::fs::metadata(path).and_then(|m| m.modified()).ok();
    Some((stamp(a.main_config()), stamp(a.our_file())))
}

/// Later rules take precedence. Return both the controlling ID and the
/// actual output bypass so every interface can label the override.
pub fn bypass_override(state: &State, active: &[u64]) -> Option<(u64, bool)> {
    state.rules.iter().rev().find_map(|rule| match rule.action {
        Action::Bypass { on } if active.contains(&rule.id) => Some((rule.id, on)),
        _ => None,
    })
}

pub fn active_rules(state: &State, ctx: &Context) -> Vec<u64> {
    state.rules.iter().filter(|r| applies(state, r, ctx)).map(|r| r.id).collect()
}

pub fn apply_effective(eff: &State, devices: &[AudioDevice], active_rules: Vec<u64>) -> Report {
    let mut rep = Report {
        active_rules,
        ..Default::default()
    };
    let Some(a) = apo::detect() else {
        rep.error = Some(if cfg!(windows) { "Equalizer APO is not installed" } else { "Easy Effects is not installed" }.into());
        return rep;
    };
    rep.hooked = a.hooked();
    // Easy Effects takes a preset; `EQUINOX_APO_CONFIG` redirects to a plain config file everywhere.
    #[cfg(not(windows))]
    if !apo::redirected() {
        match crate::easyeffects::apply(&a.config, eff) {
            Ok(w) => rep.written = w,
            Err(e) => rep.error = Some(format!("can't write the Easy Effects preset: {e}")),
        }
        if let Err(e) = crate::easyeffects::apply_mic(eff) {
            rep.error.get_or_insert(format!("can't write the Easy Effects microphone preset: {e}"));
        }
        rep.hooked = a.hooked();
        rep.apo = Some(a);
        return rep;
    }
    match a.write(&render(eff, devices)) {
        Ok(w) => {
            rep.written = w;
            if !apo::redirected() {
                crate::effectpack::sync_name(eff);
            }
        }
        Err(e) => rep.error = Some(format!("can't write {}: {e}", a.our_file().display())),
    }
    rep.apo = Some(a);
    rep
}

/// One-shot for the CLI and tray: fresh devices and context, then apply.
pub fn apply_now(state: &State) -> Report {
    let devices = crate::devices::list();
    let ctx = Context::capture(state, &devices);
    apply(state, &devices, &ctx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Band, FilterKind};

    fn dev(id: &str) -> AudioDevice {
        AudioDevice {
            id: id.into(),
            name: "Headphones".into(),
            interface: "Test".into(),
            active: true,
            form: crate::devices::Form::Headphones,
            apo: true,
            default: true,
            capture: false,
        }
    }

    #[test]
    fn microphones_render_in_the_capture_stage() {
        let mut s = State::default();
        let text = render(&s, &[]);
        assert!(!text.contains("Stage: capture"), "no microphone set up yet: {text}");
        assert!(text.contains("Stage: post-mix"), "outputs never run on microphones: {text}");

        let mic = Target::Mic("{mic}".into());
        s.mic_mut("{mic}", "Microphone (Test)");
        assert!(!render(&s, &[]).contains("Stage: capture"), "a flat microphone writes nothing");
        s.chain_mut(&mic).profile = s.find_profile_in("voice clarity", Some(true));
        let text = render(&s, &[]);
        let (out, cap) = text.split_once("Stage: capture").expect("capture section");
        assert!(
            out.trim_end().ends_with("Device: all"),
            "the stage line must be visible to every endpoint: {text}"
        );
        assert!(cap.contains("Device: {mic}"), "{text}");
        assert!(cap.contains("HPQ Fc 80.0 Hz"), "{text}");
        assert!(!out.contains("HPQ Fc 80.0 Hz"), "{text}");

        // Per-device outputs end on a Device line that excludes the microphone;
        // the reset has to come after it.
        let mut per = s.clone();
        per.detach_device("{abc}", "Headphones");
        let text = render(&per, &[dev("{abc}")]);
        let reset = text.find("Device: all").expect("reset");
        assert!(
            text.find("Device: {abc}").unwrap() < reset && reset < text.find("Stage: capture").unwrap(),
            "{text}"
        );

        // The two bypasses are independent.
        s.bypass = true;
        assert!(render(&s, &[]).contains("HPQ Fc 80.0 Hz"));
        s.bypass = false;
        s.mic_bypass = true;
        let text = render(&s, &[]);
        assert!(!text.contains("HPQ"), "{text}");
    }

    #[test]
    fn setups_own_their_eq_and_presets_stay_untouched() {
        let mut s = State::default();
        let t = Target::Global;
        // sync_setups must never auto-create setups behind the user's back.
        s.mic_mut("{mic-1}", "Mic 1");
        s.sync_setups();
        assert!(s.setups.is_empty());

        let a = s.add_setup(&t, "Mine");
        let preset = s.find_profile("bass boost").unwrap();
        s.global.profile = Some(preset);
        let before = s.profile(preset).unwrap().clone();
        // All editors copy a preset before the first change.
        let id = s.editable_profile(&t);
        s.profile_mut(id).unwrap().tone.bass += 3.0;
        s.sync_setups();
        assert_eq!(s.profile(preset).unwrap(), &before);
        let mine = s.global.profile.unwrap();
        assert_ne!(mine, preset);
        assert!(s.profile(mine).unwrap().private);
        // The active setup followed the edit.
        assert_eq!(s.active_setup, Some(a));
        assert_eq!(s.setups.iter().find(|x| x.id == a).unwrap().chain.profile, Some(mine));
        // A second setup is independent of the first.
        let b = s.add_setup(&t, "Other");
        let other = s.global.profile.unwrap();
        assert_ne!(other, mine);
        s.profile_mut(other).unwrap().tone.bass = -5.0;
        assert_ne!(s.profile(mine).unwrap().tone.bass, -5.0);
        // Deleting a setup frees its private profile and never recreates a setup.
        s.apply_setup(&t, a);
        s.delete_setup(b);
        s.sync_setups();
        assert!(s.profile(other).is_none());
        assert_eq!(s.setups.len(), 1);
        // Private profiles never show up as presets.
        assert!(s.profiles_for(false).all(|p| !p.private));
    }

    #[test]
    fn microphone_profiles_are_kept_apart() {
        let s = State::default();
        assert!(s.profiles_for(true).count() >= 5);
        assert!(s.profiles_for(false).all(|p| !p.mic));
        assert_eq!(s.chain(&Target::Mic("{nope}".into())), &Chain::FLAT);
        // A state file from before microphones gets the starter mic profiles once.
        let mut old = State::default();
        old.profiles.retain(|p| !p.mic);
        old.mic_presets = false;
        let n = old.profiles.len();
        old.seed_mic_presets();
        assert!(old.profiles.len() > n);
        let again = old.profiles.len();
        old.seed_mic_presets();
        assert_eq!(old.profiles.len(), again);
    }

    #[test]
    fn renders_global_with_preamp() {
        let mut s = State::default();
        let id = s.find_profile("bass boost").unwrap();
        s.global.profile = Some(id);
        let text = render(&s, &[]);
        assert!(text.contains("Preamp: -"), "{text}");
        assert!(text.contains("Filter: ON LSC Fc 105.0 Hz Gain 6.00 dB"), "{text}");
    }

    #[test]
    fn per_device_and_bypass() {
        let mut s = State::default();
        s.detach_device("{abc}", "Headphones");
        s.device_mut("{abc}", "").chain.profile = s.find_profile("bright");
        let text = render(&s, &[dev("{abc}")]);
        assert!(text.contains("Device: {abc}"));
        assert!(text.contains("HSC"));
        s.bypass = true;
        let text = render(&s, &[dev("{abc}")]);
        assert!(!text.contains("Filter:"));
        assert!(text.contains("Preamp:"), "level-matched bypass keeps preamp: {text}");
    }

    #[test]
    fn invalid_actions_are_inactive_until_repaired() {
        let mut state = State::default();
        let mic = Target::Mic("mic".into());
        let mic_setup = state.add_setup(&mic, "Voice");
        let mic_profile = state.profiles_for(true).next().unwrap().id;
        let target = Target::Global;
        let profile = state.profiles_for(false).next().unwrap().id;
        let deleted = state.add_setup(&target, "Deleted");
        state.delete_setup(deleted);
        let id = state.new_id();
        let ctx = Context::default();
        for action in [
            Action::UseSetup {
                target: target.clone(),
                setup: 0,
            },
            Action::UseSetup {
                target: target.clone(),
                setup: deleted,
            },
            Action::UseSetup {
                target: target.clone(),
                setup: mic_setup,
            },
            Action::UseProfile {
                target: target.clone(),
                profile: 0,
            },
            Action::UseProfile {
                target: target.clone(),
                profile: mic_profile,
            },
            Action::UseProfile {
                target: mic.clone(),
                profile,
            },
            Action::Strength {
                target: Target::Device(String::new()),
                value: 0.1,
            },
            Action::Strength {
                target: mic.clone(),
                value: 0.2,
            },
        ] {
            state.rules = vec![Rule {
                id,
                name: "Needs repair".into(),
                enabled: true,
                trigger: Trigger::TimeRange {
                    start: "22:00".into(),
                    end: "07:00".into(),
                },
                action,
            }];
            assert!(rule_active(&state.rules[0], &ctx));
            let (eff, active) = effective(&state, &ctx);
            assert_eq!(eff, state);
            assert!(active.is_empty());
            assert_eq!(active_rules(&state, &ctx), active);
        }
        state.rules[0].action = Action::UseProfile { target, profile };
        let (eff, active) = effective(&state, &ctx);
        assert_eq!(eff.global.profile, Some(profile));
        assert_eq!(active, vec![id]);
        assert_eq!(active_rules(&state, &ctx), active);
    }

    #[test]
    fn rules_override() {
        let mut s = State::default();
        let night = s.find_profile("late night").unwrap();
        let id = s.new_id();
        s.rules.push(Rule {
            id,
            name: "night".into(),
            enabled: true,
            trigger: Trigger::TimeRange {
                start: "22:00".into(),
                end: "07:00".into(),
            },
            action: Action::UseProfile {
                target: Target::Global,
                profile: night,
            },
        });
        let ctx = Context {
            minutes: 23 * 60,
            ..Default::default()
        };
        let (eff, active) = effective(&s, &ctx);
        assert_eq!(active, vec![id]);
        assert_eq!(eff.global.profile, Some(night));
        let ctx = Context {
            minutes: 12 * 60,
            ..Default::default()
        };
        assert!(effective(&s, &ctx).1.is_empty());
    }

    #[test]
    fn correction_strength_scales() {
        let mut s = State::default();
        s.global.profile = s.find_profile("flat");
        s.global.correction = Some(crate::model::Correction {
            name: "x".into(),
            source: String::new(),
            filters: vec![Band::new(FilterKind::Peak, 1000.0, 6.0, 1.0)],
            graphic: vec![],
        });
        s.global.strength = 0.5;
        let r = resolve(&s, &s.global);
        assert!((r.correction[0].gain - 3.0).abs() < 1e-6);
        assert!((r.preamp + 3.0).abs() < 0.11);
    }

    #[test]
    fn setup_rules_and_per_device_setups() {
        let mut s = State::default();
        s.sync_setups();
        let a = s.add_setup(&Target::Global, "Headphones");
        s.global.balance = 2.0;
        s.sync_setups();
        let b = s.add_setup(&Target::Global, "Speakers");
        s.global.balance = -1.5;
        s.sync_setups();
        assert_eq!(s.find_setup("head", false), Some(a));

        // Rule switches to setup A.
        let rid = s.new_id();
        s.rules.push(Rule {
            id: rid,
            name: "Night".into(),
            enabled: true,
            trigger: Trigger::TimeRange {
                start: "22:00".into(),
                end: "07:00".into(),
            },
            action: Action::UseSetup {
                target: Target::Global,
                setup: a,
            },
        });
        let (eff, active) = effective(
            &s,
            &Context {
                minutes: 23 * 60,
                ..Default::default()
            },
        );
        assert_eq!(active, vec![rid]);
        assert_eq!(eff.active_setup, Some(a));
        assert!((eff.global.balance - 2.0).abs() < 1e-6);

        // Detached device tracks its own active setup independently of Global.
        s.detach_device("{dev-1}", "DAC");
        let dev = Target::Device("{dev-1}".into());
        s.apply_setup(&dev, a);
        assert_eq!(s.active_setup_for(&dev), Some(a));
        assert_eq!(s.active_setup_for(&Target::Global), Some(b));
        assert!((s.chain(&dev).balance - 2.0).abs() < 1e-6);
    }
}
