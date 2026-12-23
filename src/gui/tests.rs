use super::*;
use equinox::model::{Action, Rule, Trigger};

fn editor() -> (egui::Context, App) {
    let ctx = egui::Context::default();
    let mut app = App::from_store(
        &ctx,
        Store::default(),
        vec![AudioDevice {
            id: "dac".into(),
            name: "Headphones".into(),
            interface: "DAC".into(),
            form: devices::Form::Headphones,
            active: true,
            default: true,
            apo: true,
            capture: false,
        }],
    );
    app.apo = Some(Apo {
        install: Default::default(),
        config: Default::default(),
        version: "test".into(),
    });
    app.hooked = true;
    app.pack = equinox::effectpack::Status::Installed;
    (ctx, app)
}

// Use real egui layout and font measurements without starting Windows audio or workers.
fn render(ctx: &egui::Context, app: &mut App, w: f32, h: f32) -> HashMap<String, egui::Rect> {
    render_sidebar(ctx, app, w, h, 210.0, vec![])
}

fn render_sidebar(
    ctx: &egui::Context,
    app: &mut App,
    w: f32,
    h: f32,
    width: f32,
    mut events: Vec<egui::Event>,
) -> HashMap<String, egui::Rect> {
    let mut labels = HashMap::new();
    for _ in 0..3 {
        let mut output = ctx.run_ui(
            egui::RawInput {
                events: std::mem::take(&mut events),
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(w, h))),
                ..Default::default()
            },
            |ui| {
                app.layout_with_sidebar(ui, width);
            },
        );
        output.textures_delta.clear();
        labels.clear();
        for item in output.shapes {
            if let egui::Shape::Text(txt) = &item.shape {
                labels.insert(
                    txt.galley.text().trim().to_owned(),
                    egui::Rect::from_min_size(txt.pos, txt.galley.size()),
                );
            }
        }
    }
    labels
}

#[cfg(windows)]
#[test]
fn rigol_settings_show_the_saved_output_without_changing_it() {
    let (ctx, mut app) = editor();
    app.page = Page::Settings;
    app.st.settings.scope.address = Some("192.168.10.3".parse().unwrap());
    app.st.settings.scope.enabled = true;
    app.agent = true;
    let before = app.st.clone();
    let labels = render(&ctx, &mut app, 1240.0, 1500.0);
    assert!(labels.contains_key("Send to Rigol"));
    assert!(labels.contains_key("Windows playback"));
    assert!(labels.contains_key("192.168.10.3"));
    assert_eq!(before, app.st);
    let draw = |app: &mut App, events| render_sidebar(&ctx, app, 1240.0, 1500.0, 210.0, events);
    let input = draw(&mut app, click_at(labels["Input"].center()));
    assert!(input.contains_key("Windows default microphone"));
    assert_eq!(app.st.settings.scope.source, equinox::scope::Source::Input);
    assert!(app.st.settings.scope.enabled);
    draw(&mut app, click_at(input["Output"].center()));
    assert_eq!(app.st, before);
}

#[test]
fn picker_keyboard_and_accessibility_report_pending_removal() {
    use egui::accesskit::Toggled;
    let (ctx, mut app) = editor();
    ctx.enable_accesskit();
    app.open_picker(None);
    let mut frame = |key: Option<egui::Key>| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(980.0, 680.0))),
                events: key
                    .into_iter()
                    .map(|key| egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: Default::default(),
                    })
                    .collect(),
                ..Default::default()
            },
            |_| app.picker_modal(&ctx),
        );
        output.textures_delta.clear();
        let tree = output.platform_output.accesskit_update.unwrap();
        let (id, node) = tree.nodes.iter().find(|(_, n)| n.role() == egui::Role::Switch)?;
        Some((tree.focus == *id, node.toggled(), node.label().unwrap().to_owned()))
    };
    frame(None);
    frame(None);
    let (focused, checked, text) = frame(Some(egui::Key::Tab)).unwrap();
    assert!(focused && checked == Some(Toggled::True));
    assert!(text.contains("Output EQ") && text.contains("Headphones (DAC)"));
    let (focused, checked, text) = frame(Some(egui::Key::Space)).unwrap();
    assert!(focused && checked == Some(Toggled::False));
    assert!(text.contains("will be removed"));
    assert!(app.devices[0].apo && app.picker.job.is_none());
}

#[cfg(windows)]
#[test]
fn rigol_pause_warning_overrides_the_old_enabled_setting() {
    let (ctx, mut app) = editor();
    app.page = Page::Settings;
    app.st.settings.scope.address = Some("192.168.10.3".parse().unwrap());
    app.st.settings.scope.enabled = true;
    app.scope_paused = true;
    let labels = render(&ctx, &mut app, 1240.0, 1500.0);
    assert!(labels.keys().any(|label| label.starts_with("Rigol paused")));
    assert!(!labels.contains_key("Start tray agent"));
}

#[test]
fn undoing_an_eq_edit_never_restarts_a_microphone_feed() {
    let (_, mut app) = editor();
    app.st.settings.scope.enabled = true;
    app.st.settings.scope.source = equinox::scope::Source::Input;
    app.st.settings.scope.address = Some("192.168.10.3".parse().unwrap());
    app.committed = app.st.clone();
    app.st.global.balance = 2.5;
    app.undo();
    app.st.settings.scope = Default::default();
    app.redo();
    assert_eq!(app.st.global.balance, 2.5);
    assert_eq!(app.st.settings.scope, Default::default());
    app.undo();
    assert_eq!(app.st.settings.scope, Default::default());
}

#[test]
fn editor_fits_minimum_and_desktop_windows() {
    for (w, h) in [(980.0, 680.0), (1240.0, 820.0)] {
        let (ctx, mut app) = editor();
        app.st.add_setup(&Target::Global, "A long studio setup that needs to be truncated");
        app.st.settings.advanced = false;
        let simple = render(&ctx, &mut app, w, h);
        let rect = |s: &str| *simple.get(s).unwrap_or_else(|| panic!("{s} missing at {w}: {:?}", simple.keys()));
        assert!(rect("Bass").right() < rect("Air").left());
        assert!(rect("Air").bottom() < h - 30.0 && rect("Air").right() < w);
        app.st.settings.advanced = true;
        let advanced = render(&ctx, &mut app, w, h);
        let add = advanced.get("+ Add band").unwrap_or_else(|| panic!("{:?}", advanced.keys()));
        assert!(add.bottom() < advanced["FREQUENCY"].top() && add.right() < w, "{add:?} at {w}");
    }
}

#[test]
fn advanced_view_leaves_flat_microphone_untouched() {
    let (ctx, mut app) = editor();
    app.page = Page::Mic;
    app.target = Target::Mic("mic".into());
    app.mics.push(AudioDevice {
        id: "mic".into(),
        name: "Microphone".into(),
        interface: "USB".into(),
        form: devices::Form::Microphone,
        active: true,
        default: true,
        apo: true,
        capture: true,
    });
    app.st.settings.advanced = true;
    let before = app.st.clone();
    let labels = render(&ctx, &mut app, 980.0, 680.0);
    assert!(labels.contains_key("+ Add band"));
    assert_eq!(before, app.st);
}

#[test]
fn pending_correction_tracks_setup_and_owner() {
    let mut st = State::default();
    let (_, rx) = channel();
    let job = PendingCorrection::new(&st, Target::Global, rx);
    assert!(job.current(&st));
    st.add_setup(&Target::Global, "Other");
    assert!(!job.current(&st));
    let (_, rx) = channel();
    let job = PendingCorrection::new(&st, Target::Device("dac".into()), rx);
    st.mode = Mode::PerDevice;
    st.detach_device("dac", "Headphones");
    assert!(!job.current(&st));
}

#[test]
fn bypass_shortcut_preserves_rule_and_manual_setting() {
    let (_, mut app) = editor();
    app.st.rules.push(Rule {
        id: 33,
        name: "Night".into(),
        enabled: true,
        trigger: Trigger::DefaultDevice { device: "dac".into() },
        action: Action::Bypass { on: true },
    });
    app.active_rules.push(33);
    let st = app.st.clone();
    app.toggle_bypass();
    assert_eq!(app.st, st);
    assert!(app.page == Page::Automation);
}
#[test]
fn wide_sidebar_leaves_controls_reachable() {
    let (ctx, mut app) = editor();
    app.st.settings.advanced = false;
    app.st.add_setup(&Target::Global, "First");
    app.st.add_setup(&Target::Global, "Second");
    let labels = render_sidebar(&ctx, &mut app, 980.0, 680.0, 420.0, vec![]);
    assert!(labels["Bass"].left() > 420.0 && labels["Air"].right() < 980.0);
    assert!(labels["Advanced"].right() < 980.0 && labels["EQ files"].right() < labels["Simple"].left());
    let pos = labels["First"].center();
    let pointer = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    render_sidebar(
        &ctx,
        &mut app,
        980.0,
        680.0,
        420.0,
        vec![egui::Event::PointerMoved(pos), pointer(true), pointer(false)],
    );
    assert_eq!(app.st.active_setup, app.st.find_setup("First", false));
    let scroll = || {
        vec![
            egui::Event::PointerMoved(egui::pos2(920.0, 560.0)),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                delta: vec2(0.0, -150.0),
                modifiers: Default::default(),
            },
        ]
    };
    let mut lower = HashMap::new();
    for _ in 0..5 {
        lower = render_sidebar(&ctx, &mut app, 980.0, 680.0, 420.0, scroll());
    }
    let balance = lower.get("Balance").unwrap_or_else(|| panic!("{:?}", lower.keys()));
    assert!(balance.right() < 980.0 && balance.bottom() < 650.0, "{balance:?}");
    assert_eq!(app.st.global.balance, 0.0);
}

#[test]
fn keyboard_fader_adjusts_and_resets() {
    let ctx = egui::Context::default();
    let mut value = 0.0;
    let mut frame = |key: Option<egui::Key>, shift| {
        let modifiers = egui::Modifiers {
            shift,
            ..Default::default()
        };
        let mut events = vec![egui::Event::ModifiersChanged(modifiers)];
        events.extend(key.into_iter().map(|key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }));
        let mut output = ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                let resp = fader(ui, &mut value, 12.0, "Bass", "", Color32::WHITE);
                if key.is_none() {
                    resp.request_focus();
                }
            },
        );
        output.textures_delta.clear();
        value
    };
    frame(None, false);
    frame(None, false);
    assert_eq!(frame(Some(egui::Key::ArrowUp), false), 0.5);
    assert_eq!(frame(Some(egui::Key::ArrowRight), true), 0.6);
    assert_eq!(frame(Some(egui::Key::Home), false), 0.0);
}

#[test]
fn cancelled_setup_leaves_editor_unchanged() {
    let (_, mut app) = editor();
    app.hooked = false;
    app.picker.open = true;
    let (tx, rx) = channel();
    app.picker.job = Some(rx);
    tx.send(Err(equinox::apo_setup::SetupError::Cancelled)).unwrap();
    let before = app.st.clone();
    app.poll_picker();
    assert!(!app.hooked && !app.picker.open && app.picker.job.is_none());
    assert_eq!(before, app.st);
}
#[test]
fn active_bypass_is_shown_consistently() {
    let (ctx, mut app) = editor();
    app.st.rules.push(Rule {
        id: 33,
        name: "Night".into(),
        enabled: true,
        trigger: Trigger::DefaultDevice { device: "dac".into() },
        action: Action::Bypass { on: true },
    });
    let mut earlier = app.st.rules[0].clone();
    earlier.action = Action::Bypass { on: false };
    earlier.id = 32;
    earlier.name = "Earlier".into();
    app.st.rules.insert(0, earlier);
    let before = app.st.clone();
    app.rule_ctx.default_device = Some("dac".into());
    (app.effective, app.active_rules) = engine::effective(&app.st, &app.rule_ctx);
    let labels = render(&ctx, &mut app, 1240.0, 820.0);
    for label in ["RULE · BYPASSED", "Bypass · flat", "Bypassed"] {
        assert!(labels.contains_key(label), "{label} missing: {:?}", labels.keys());
    }
    assert!(labels.keys().all(|s| !s.starts_with("No clipping")));
    assert!(labels.keys().all(|s| !s.contains("forced on")));
    assert_eq!(app.st, before);
    assert!(!app.st.bypass);
}

#[test]
fn closing_search_discards_its_receiver() {
    let (_, mut app) = editor();
    let (tx, rx) = channel();
    app.aeq.pending = Some(PendingCorrection::new(&app.st, Target::Global, rx));
    app.aeq.close();
    assert!(tx.send(Err("late response".into())).is_err());
}
#[test]
fn late_completion_can_only_be_recovered_explicitly() {
    let (ctx, mut app) = editor();
    let original = app.st.add_setup(&Target::Global, "Studio");
    let (tx, rx) = channel();
    app.aeq.pending = Some(PendingCorrection::new(&app.st, Target::Global, rx));
    app.st.add_setup(&Target::Global, "Headphones");
    app.st.bypass = true;
    let before = app.st.clone();
    tx.send(Ok(Correction {
        name: "Test".into(),
        source: "Fixture".into(),
        filters: vec![],
        graphic: vec![],
    }))
    .unwrap();
    app.poll_jobs();
    assert_eq!(before, app.st);
    assert_eq!(app.aeq.offer.as_ref().unwrap().0, original);
    let labels = render(&ctx, &mut app, 980.0, 680.0);
    assert!(labels.contains_key("Apply to saved setup"));
    let pos = labels["Apply to saved setup"].center();
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    render_sidebar(
        &ctx,
        &mut app,
        980.0,
        680.0,
        210.0,
        vec![egui::Event::PointerMoved(pos), button(true), button(false)],
    );
    assert!(app.st.bypass);
    assert_eq!(app.st.global, before.global);
    assert_eq!(app.st.setup(original).unwrap().chain.correction.as_ref().unwrap().name, "Test");
}
#[cfg(windows)]
#[test]
fn auto_follows_windows_and_keeps_assignments_in_reach() {
    let (ctx, mut app) = editor();
    let a = app.st.add_setup(&Target::Global, "Audio Technica ATH-M50xSTS-WL");
    let b = app.st.add_setup(&Target::Global, "Desk");
    app.devices[0].interface = "ATH-M50xSTS-WL".into();
    let mut desk = app.devices[0].clone();
    desk.id = "desk".into();
    desk.interface = "Desktop DAC".into();
    desk.default = false;
    app.devices.push(desk);
    app.st.mode = Mode::Auto;
    devices::link_new_outputs(&mut app.st, &app.devices);
    app.st.assign_output("desk", "Desktop DAC", Some(b));
    app.sync_target();
    assert_eq!(app.st.active_setup_for(&app.target), Some(a));
    let before = app.st.clone();
    app.devices[1].default = true;
    app.devices[0].default = false;
    app.sync_target();
    assert_eq!(app.st.active_setup_for(&app.target), Some(b));
    let labels = render_sidebar(&ctx, &mut app, 980.0, 680.0, 420.0, vec![]);
    let assign = labels["Assign setups…"];
    assert!(assign.right() < 980.0 && assign.left() > labels["Per device"].right());
    assert!(labels["Desk"].right() < 980.0);
    let pos = assign.center();
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    let modal = render_sidebar(
        &ctx,
        &mut app,
        980.0,
        680.0,
        420.0,
        vec![egui::Event::PointerMoved(pos), button(true), button(false)],
    );
    assert!(app.assignments_open);
    assert!(modal.contains_key("Windows default") && modal.contains_key("Connected"));
    app.assignments_open = false;
    app.devices.clear();
    app.sync_target();
    let labels = render(&ctx, &mut app, 980.0, 680.0);
    assert!(labels.contains_key("Waiting for a Windows playback device"));
    assert_eq!(app.st, before);
}

fn click_at(pos: egui::Pos2) -> Vec<egui::Event> {
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    vec![egui::Event::PointerMoved(pos), button(true), button(false)]
}

#[cfg(windows)]
#[test]
fn input_auto_switches_live_and_returns_to_the_manual_microphone() {
    let (ctx, mut app) = editor();
    app.page = Page::Mic;
    app.mics = (0..2)
        .map(|i| AudioDevice {
            id: format!("mic{i}"),
            interface: format!("Headset {i}"),
            name: "Microphone".into(),
            form: devices::Form::Microphone,
            capture: true,
            default: i == 0,
            ..app.devices[0].clone()
        })
        .collect();
    let a = app.st.add_setup(&Target::Mic("mic0".into()), "Calls");
    let b = app.st.add_setup(&Target::Mic("mic1".into()), "Studio");
    app.mic_sel = Some("mic1".into());
    app.sync_target();
    let draw = |app: &mut App, events| render_sidebar(&ctx, app, 980.0, 680.0, 420.0, events);
    let labels = draw(&mut app, vec![]);
    let labels = draw(&mut app, click_at(labels["Auto"].center()));
    assert!(app.st.input_auto);
    assert_eq!(app.st.mode, Mode::Global);
    assert_eq!(app.st.active_setup_for(&app.target), Some(a));
    let assign = labels["Assign setups…"];
    assert!(assign.left() > labels["Manual"].right() && assign.right() < labels["🎧  Hear yourself"].left());
    let modal = draw(&mut app, click_at(assign.center()));
    assert!(app.assignments_open);
    assert!(modal.contains_key("Windows default") && modal.contains_key("Connected"));
    app.assignments_open = false;
    app.mics[0].default = false;
    app.mics[1].default = true;
    app.sel_band = Some(0);
    app.sync_target();
    assert!(app.sel_band.is_none());
    assert_eq!(app.st.active_setup_for(&app.target), Some(b));
    app.mics[1].default = false;
    app.sync_target();
    let waiting = draw(&mut app, vec![]);
    assert!(waiting.contains_key("Waiting for a Windows input device"));
    assert!(!waiting.contains_key("Bass"));
    app.mics[0].default = true;
    app.sync_target();
    assert_eq!(app.st.active_setup_for(&app.target), Some(a));
    let labels = draw(&mut app, vec![]);
    draw(&mut app, click_at(labels["Manual"].center()));
    assert!(!app.st.input_auto);
    assert_eq!(app.st.active_setup_for(&app.target), Some(b));
}

#[test]
fn gremio_blue_is_selectable_and_persists() {
    let (ctx, mut app) = editor();
    let blue = Color32::from_rgb(13, 128, 191);
    let mut frame = |events| {
        let mut out = ctx.run_ui(
            egui::RawInput {
                events,
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(740.0, 126.0))),
                ..Default::default()
            },
            |ui| app.accent_picker(ui),
        );
        out.textures_delta.clear();
        out.shapes
            .iter()
            .find_map(|s| {
                if let egui::Shape::Circle(c) = &s.shape
                    && c.fill == blue
                {
                    Some(c.center)
                } else {
                    None
                }
            })
            .unwrap()
    };
    let pos = frame(vec![]);
    frame(click_at(pos));
    assert_eq!(app.accent, blue);
    let loaded: State = serde_json::from_slice(&serde_json::to_vec(&app.st).unwrap()).unwrap();
    assert_eq!(loaded.settings.accent, [13, 128, 191]);
}
