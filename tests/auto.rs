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
