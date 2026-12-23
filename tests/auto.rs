use equinox::{
    devices::{self, AudioDevice, Form},
    engine::{self, Context},
    model::{Action, Chain, Mode, Rule, State, Target, Trigger},
};

fn output(id: &str, name: &str, default: bool) -> AudioDevice {
    AudioDevice {
        id: id.into(),
        name: "Speakers".into(),
        interface: name.into(),
        form: Form::Speakers,
        active: true,
        default,
        apo: true,
        capture: false,
    }
}

#[test]
fn matches_unique_models_and_remembers_overrides() {
    let mut s = State::default();
    let ath = s.add_setup(&Target::Global, "Audio Technica ATH-M50xSTS-WL");
    let other = s.add_setup(&Target::Global, "Studio");
    let mut d = output("headset", "ATH-M50xSTS-WL", true);
    assert_eq!(devices::suggested_setup(&s, &d), Some(ath));
    assert_eq!(devices::suggested_setup(&s, &output("dac", "USB DAC", false)), None);
    assert_eq!(devices::suggested_setup(&s, &output("dac", "ATH-M50xSTS", false)), None);
    assert!(!devices::link_new_outputs(&mut s, std::slice::from_ref(&d)));
    s.mode = Mode::Auto;
    assert!(devices::link_new_outputs(&mut s, std::slice::from_ref(&d)));
    assert_eq!(s.auto_setup("HEADSET").unwrap().id, ath);
    let another = s.add_setup(&Target::Global, "Alternate ATH-M50xSTS-WL");
    assert_eq!(devices::suggested_setup(&s, &d), None);
    s.assign_output(&d.id, &d.label(), Some(other));
    s.rename_setup(other, "Renamed").unwrap();
    s.delete_setup(another);
    assert!(!devices::link_new_outputs(&mut s, std::slice::from_ref(&d)));
    assert_eq!(s.auto_setup("headset").unwrap().name, "Renamed");
    s.delete_setup(other);
    assert!(!devices::link_new_outputs(&mut s, std::slice::from_ref(&d)));
    assert_eq!(s.chain(&Target::Device("headset".into())), &Chain::FLAT);
    d.capture = true;
    assert!(devices::current_output(&[d]).is_none());
}

#[test]
fn switching_outputs_preserves_manual_modes_and_mics() {
    let mut s = State::default();
    s.global.auto_preamp = false;
    s.global.preamp = -3.0;
    let a = s.add_setup(&Target::Global, "Headphones");
    let t = Target::Device("dac".into());
    s.detach_device("dac", "USB DAC");
    let b = s.add_setup(&t, "Speakers");
    s.chain_mut(&t).preamp = -8.0;
    let m = s.add_setup(&Target::Mic("mic".into()), "Voice");
    s.sync_setups();
    let before = s.clone();
    s.mode = Mode::Auto;
    let mut outputs = [output("hp", "USB", true), output("dac", "USB DAC", false)];
    assert!(devices::link_new_outputs(&mut s, &outputs));
    assert_eq!(s.auto_setup("dac").unwrap().id, b);
    assert!(!s.assign_output("hp", "USB", Some(m)));
    s.assign_output("hp", "USB", Some(a));
    s.sync_setups();
    for (index, sid, gain) in [(0, a, -3.0), (1, b, -8.0), (0, a, -3.0)] {
        outputs[0].default = index == 0;
        outputs[1].default = index == 1;
        let target = devices::output_target(s.mode, &outputs);
        let (eff, _) = engine::effective(
            &s,
            &Context {
                default_device: Some(outputs[index].id.clone()),
                ..Default::default()
            },
        );
        assert_eq!(eff.active_setup_for(&target), Some(sid));
        assert_eq!(eff.chain(&target).preamp, gain);
        let config = engine::render(&eff, &outputs);
        assert!(config.contains("Device: hp\nPreamp: -3.0 dB"));
        assert!(config.contains("Device: dac\nPreamp: -8.0 dB"));
    }
    assert_eq!(before.global, s.global);
    assert_eq!(before.devices, s.devices);
    assert_eq!(before.mics, s.mics);
    assert_eq!(before.setups, s.setups);
    let mut loaded: State = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
    loaded.chain_mut(&t).balance = 2.0;
    loaded.sync_setups();
    assert_eq!(loaded.setup(b).unwrap().chain.balance, 2.0);
    assert_eq!(loaded.setup(a).unwrap().chain.balance, 0.0);
    loaded.mode = Mode::PerDevice;
    assert_eq!(loaded.chain(&t).balance, 2.0);
}

#[test]
fn rules_override_only_current_endpoint_even_when_links_share_a_setup() {
    let mut s = State::default();
    let a = s.add_setup(&Target::Global, "Shared");
    let b = s.add_setup(&Target::Global, "Night");
    s.global.balance = 4.0;
    s.sync_setups();
    s.mode = Mode::Auto;
    for id in ["a", "b"] {
        s.assign_output(id, id, Some(a));
    }
    let id = s.new_id();
    s.rules.push(Rule {
        id,
        enabled: true,
        name: "Night".into(),
        trigger: Trigger::TimeRange {
            start: "22:00".into(),
            end: "07:00".into(),
        },
        action: Action::UseSetup {
            target: Target::Global,
            setup: b,
        },
    });
    for (default, other) in [("a", "b"), ("b", "a")] {
        let ctx = Context {
            default_device: Some(default.into()),
            minutes: 0,
            ..Default::default()
        };
        let (eff, active) = engine::effective(&s, &ctx);
        assert_eq!(active, vec![id]);
        assert_eq!(eff.chain(&Target::Device(default.into())).balance, 4.0);
        assert_eq!(eff.chain(&Target::Device(other.into())).balance, 0.0);
        assert_eq!(s.auto_setup(default).unwrap().id, a);
    }
    assert!(engine::active_rules(&s, &Context::default()).is_empty());
    assert_eq!(s.chain(&Target::Device("unknown".into())), &Chain::FLAT);
    s.chain_mut(&Target::Device("unknown".into())).balance = 1.0;
    assert_eq!(s.auto_setup("unknown").unwrap().chain.balance, 1.0);
    assert_eq!(s.setup(a).unwrap().chain.balance, 0.0);
}

fn input(id: &str, name: &str, default: bool) -> AudioDevice {
    AudioDevice {
        name: "Microphone".into(),
        form: Form::Microphone,
        capture: true,
        ..output(id, name, default)
    }
}

#[test]
fn matching_keeps_input_and_output_setups_separate_and_preserves_custom_eq() {
    let mut s = State::default();
    let model = "ATH-M50xSTS-WL";
    let out = s.add_setup(&Target::Global, model);
    let voice = s.add_setup(&Target::Mic("old".into()), model);
    let custom = Target::Mic("broadcast".into());
    s.chain_mut(&custom).auto_preamp = false;
    s.chain_mut(&custom).preamp = -4.0;
    s.sync_setups();
    let mixed = [
        output("out", model, true),
        input("broadcast", model, false),
        input("mic", model, true),
    ];
    let target = Target::Mic("mic".into());
    assert_eq!(devices::current_input(&mixed).unwrap().id, "mic");
    assert!(!devices::link_new_inputs(&mut s, &mixed));
    s.input_auto = true;
    assert!(!s.assign(&target, model, Some(out)));
    assert!(devices::link_new_inputs(&mut s, &mixed));
    assert_eq!(s.auto_inputs.len(), 1);
    assert_eq!(s.auto_input("MIC").unwrap().setup, Some(voice));
    assert_eq!(s.chain(&custom).preamp, -4.0);
    assert_eq!(s.mode, Mode::Global);
    s.mode = Mode::Auto;
    assert!(devices::link_new_outputs(&mut s, &mixed));
    assert_eq!(s.auto_outputs.len(), 1);
    assert_eq!(s.auto_setup("out").unwrap().id, out);
    s.set_active_setup(&target, None);
    assert!(!devices::link_new_inputs(&mut s, &mixed));
    assert_eq!(s.chain(&target), &Chain::FLAT);
    s.chain_mut(&target).preamp = -6.0;
    assert_ne!(s.active_setup_for(&target).unwrap(), voice);
    assert_eq!(s.setup(voice).unwrap().chain, Chain::FLAT);
    assert_eq!(s.chain(&custom).preamp, -4.0);
    assert!(s.validate().is_ok());
    s.auto_inputs[0].setup = Some(out);
    assert!(s.validate().is_err());
}

#[test]
fn auto_inputs_render_per_endpoint_and_restore_manual_assignments() {
    let mut s = State::default();
    let headset = Target::Mic("hs".into());
    let desktop = Target::Mic("desk".into());
    let mut inputs = [input("hs", "Headset", true), input("desk", "Desk mic", false)];
    let mut ids = vec![];
    for (t, gain, name) in [(&headset, -2.0, "Headset voice"), (&desktop, -5.0, "Podcast")] {
        s.chain_mut(t).auto_preamp = false;
        s.chain_mut(t).preamp = gain;
        ids.push(s.add_setup(t, name));
    }
    s.sync_setups();
    let before = engine::render(&s, &[]);
    s.input_auto = true;
    assert!(devices::link_new_inputs(&mut s, &inputs));
    assert_eq!(s.active_setup_for(&headset), Some(ids[0]));
    assert_eq!(s.active_setup_for(&desktop), Some(ids[1]));
    s.apply_setup(&headset, ids[1]);
    s.chain_mut(&headset).preamp = -7.0;
    s.sync_setups();
    assert_eq!(s.setup(ids[0]).unwrap().chain.preamp, -2.0);
    let mut s: State = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
    let (eff, _) = engine::effective(&s, &Context::default());
    let config = engine::render(&eff, &[]);
    let (_, capture) = config.split_once("Stage: capture\n").unwrap();
    assert!(capture.contains("Device: hs\nPreamp: -7.0 dB"));
    assert!(capture.contains("Device: desk\nPreamp: -7.0 dB"));
    s.mic_bypass = true;
    s.settings.level_matched_bypass = false;
    assert!(!engine::render(&s, &[]).contains("Stage: capture"));
    s.mic_bypass = false;
    s.input_auto = false;
    assert_eq!(s.active_setup_for(&headset), Some(ids[0]));
    assert_eq!(s.chain(&headset).preamp, -2.0);
    assert!(before.contains("Device: hs\nPreamp: -2.0 dB"));
    s.input_auto = true;
    s.remove_setup(&desktop, ids[1]);
    assert_eq!(s.active_setup_for(&headset), None);
    assert_eq!(s.active_setup_for(&desktop), None);
    assert!(!devices::link_new_inputs(&mut s, &inputs));
    inputs[0].active = false;
    assert!(devices::current_input(&inputs).is_none());
    assert!(s.validate().is_ok());
}
