//! Automation page: rules (device / time / app -> profile / bypass / strength) and hotkeys.

use eframe::egui::{self, Align, Layout, RichText, Sense, Ui, vec2};
use equinox::devices::AudioDevice;
use equinox::engine::{action_issue, parse_hhmm};
use equinox::model::{Action, Mode, Rule, State, Target, Trigger};
use equinox::sys;

use super::App;
use super::theme::*;

fn template_profile(state: &State, target: &Target, preferred: &str) -> Option<u64> {
    let current = state.chain(target).profile;
    state
        .profiles_for(false)
        .min_by_key(|p| (!p.name.eq_ignore_ascii_case(preferred), Some(p.id) != current))
        .map(|p| p.id)
}

fn action_options(setup: Option<u64>, profile: Option<u64>) -> [Option<Action>; 4] {
    [
        setup.map(|setup| Action::UseSetup {
            target: Target::Global,
            setup,
        }),
        profile.map(|profile| Action::UseProfile {
            target: Target::Global,
            profile,
        }),
        Some(Action::Bypass { on: true }),
        Some(Action::Strength {
            target: Target::Global,
            value: 0.5,
        }),
    ]
}

impl App {
    pub fn automation_page(&mut self, ui: &mut Ui) {
        egui::ScrollArea::vertical().id_salt("auto").auto_shrink([false, false]).show(ui, |ui| super::centered(ui, 900.0, |ui| {
            ui.add_space(10.0);
            heading(ui, "Automation");
            ui.label(
                RichText::new("Rules change your sound on their own: when an output becomes the default, at certain hours, or while an app runs. When several match, the lower one wins.")
                    .color(DIM),
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                if self.agent {
                    ui.painter().circle_filled(r.center(), 3.5, GOOD);
                    ui.label(RichText::new("Background agent running in the tray, so rules and hotkeys work with this window closed.").size(12.5).color(DIM));
                } else {
                    ui.painter().circle_filled(r.center(), 3.5, WARN);
                    ui.label(RichText::new("Rules only run while this window is open.").size(12.5).color(DIM));
                    if ghost(ui, "Start background agent").clicked() {
                        self.start_agent(super::AgentRequest::Start);
                    }
                }
            });
            ui.add_space(12.0);

            caption(ui, "Add a rule");
            ui.horizontal_wrapped(|ui| {
                let preset_button = |ui: &mut Ui, title: &str, preferred: &str| {
                    let profile = template_profile(&self.st, &self.target, preferred);
                    let button = ui.add_enabled_ui(profile.is_some(), |ui| ghost(ui, title)).inner;
                    let clicked = button.on_disabled_hover_text("Add an output profile first.").clicked();
                    profile.filter(|_| clicked).map(|profile| Action::UseProfile { target: Target::Global, profile })
                };
                let mut add = None;
                if let Some(action) = preset_button(ui, "🎧  When an output is selected", "") {
                    let dev = self.devices.iter().find(|d| d.form.is_headphone() && d.active).or(self.devices.iter().find(|d| d.default));
                    add = Some((
                        "Headphones".to_string(),
                        Trigger::DefaultDevice { device: dev.map(|d| d.id.clone()).unwrap_or_default() },
                        action,
                    ));
                }
                if let Some(action) = preset_button(ui, "🌙  Night mode", "late night") {
                    add = Some((
                        "Night mode".into(),
                        Trigger::TimeRange { start: "22:00".into(), end: "07:00".into() },
                        action,
                    ));
                }
                if let Some(action) = preset_button(ui, "🎮  While a game runs", "footsteps") {
                    add = Some((
                        "Gaming".into(),
                        Trigger::AppRunning { exe: "cs2.exe".into() },
                        action,
                    ));
                }
                if ghost(ui, "⏻  Bypass while an app runs").clicked() {
                    add = Some(("Bypass for app".into(), Trigger::AppRunning { exe: "obs64.exe".into() }, Action::Bypass { on: true }));
                }
                if let Some((name, trigger, action)) = add {
                    let id = self.st.new_id();
                    self.st.rules.push(Rule { id, name, enabled: true, trigger, action });
                }
            });
            ui.add_space(12.0);

            if self.st.rules.is_empty() {
                card().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new("No rules yet. Start from one of the templates above.").color(DIM));
                });
            }
            let mut rules = self.st.rules.clone();
            let mut remove = None;
            let mut swap = None;
            let n = rules.len();
            for (i, r) in rules.iter_mut().enumerate() {
                match self.rule_card(ui, r, i, n) {
                    RuleOp::None => {}
                    RuleOp::Remove => remove = Some(i),
                    RuleOp::Up => swap = Some((i, i - 1)),
                    RuleOp::Down => swap = Some((i, i + 1)),
                }
                ui.add_space(8.0);
            }
            if let Some(i) = remove {
                rules.remove(i);
            }
            if let Some((a, b)) = swap {
                rules.swap(a, b);
            }
            if rules != self.st.rules {
                self.st.rules = rules;
            }

            ui.add_space(16.0);
            caption(ui, "Global hotkeys");
            card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                let mut on = self.st.settings.hotkeys;
                if switch_row(ui, &mut on, self.accent, "Enable hotkeys", "Handled by the background agent, so they work in any app") {
                    self.st.settings.hotkeys = on;
                }
                ui.add_space(6.0);
                for (k, d) in [("Ctrl + Alt + E", "Toggle EQ / bypass"), ("Ctrl + Alt + .", "Next setup"), ("Ctrl + Alt + ,", "Previous setup")] {
                    ui.horizontal(|ui| {
                        ui.allocate_ui_with_layout(vec2(140.0, 20.0), Layout::left_to_right(Align::Center), |ui| {
                            ui.label(RichText::new(k).monospace().color(WHITE));
                        });
                        ui.label(RichText::new(d).color(DIM));
                    });
                }
            });
        }));
    }

    fn rule_card(&mut self, ui: &mut Ui, r: &mut Rule, i: usize, n: usize) -> RuleOp {
        let mut op = RuleOp::None;
        let active = self.active_rules.contains(&r.id) && action_issue(&self.st, &r.action).is_none();
        let devices: Vec<AudioDevice> = self.devices.clone();
        // Rules act on outputs, so they offer output setups and profiles.
        let setups: Vec<(u64, String)> = self.st.setups.iter().filter(|x| !x.mic).map(|x| (x.id, x.name.clone())).collect();
        let profiles: Vec<(u64, String)> = self.st.profiles_for(false).map(|p| (p.id, p.name.clone())).collect();
        let per_device = self.st.mode != Mode::Global;
        let auto = self.st.mode == Mode::Auto;
        let accent = self.accent;
        let frame = if active {
            card().stroke(egui::Stroke::new(1.0, accent.gamma_multiply(0.5)))
        } else {
            card()
        };
        frame.show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                switch(ui, &mut r.enabled, accent, &r.name);
                ui.add(
                    egui::TextEdit::singleline(&mut r.name)
                        .frame(egui::Frame::NONE)
                        .desired_width(260.0)
                        .font(egui::FontId::new(14.5, semibold())),
                );
                if active {
                    ui.label(RichText::new("● active now").size(11.5).color(accent));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if flat(ui, RichText::new("✕").color(DIM)).on_hover_text("Delete rule").clicked() {
                        op = RuleOp::Remove;
                    }
                    if i + 1 < n
                        && flat(ui, RichText::new("↓").color(DIM))
                            .on_hover_text("Lower priority… (later rules win)")
                            .clicked()
                    {
                        op = RuleOp::Down;
                    }
                    if i > 0 && flat(ui, RichText::new("↑").color(DIM)).clicked() {
                        op = RuleOp::Up;
                    }
                });
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(vec2(46.0, 24.0), Layout::left_to_right(Align::Center), |ui| caption(ui, "When"));
                let kind = match r.trigger {
                    Trigger::DefaultDevice { .. } => 0,
                    Trigger::TimeRange { .. } => 1,
                    Trigger::AppRunning { .. } => 2,
                };
                let mut k = kind;
                egui::ComboBox::from_id_salt(("trig", r.id))
                    .width(170.0)
                    .selected_text(["Output device is", "Time is between", "App is running"][k])
                    .show_ui(ui, |ui| {
                        for (v, l) in ["Output device is", "Time is between", "App is running"].iter().enumerate() {
                            ui.selectable_value(&mut k, v, *l);
                        }
                    });
                if k != kind {
                    r.trigger = match k {
                        0 => Trigger::DefaultDevice {
                            device: devices.iter().find(|d| d.default).map(|d| d.id.clone()).unwrap_or_default(),
                        },
                        1 => Trigger::TimeRange {
                            start: "22:00".into(),
                            end: "07:00".into(),
                        },
                        _ => Trigger::AppRunning { exe: String::new() },
                    };
                }
                match &mut r.trigger {
                    Trigger::DefaultDevice { device } => {
                        let label = devices
                            .iter()
                            .find(|d| &d.id == device)
                            .map(|d| d.label())
                            .or_else(|| self.st.device(device).map(|d| d.name.clone()))
                            .unwrap_or("Choose…".into());
                        egui::ComboBox::from_id_salt(("dev", r.id))
                            .width(300.0)
                            .selected_text(label)
                            .show_ui(ui, |ui| {
                                for d in &devices {
                                    ui.selectable_value(
                                        device,
                                        d.id.clone(),
                                        format!("{}{}", d.label(), if d.active { "" } else { "  (unplugged)" }),
                                    );
                                }
                            });
                    }
                    Trigger::TimeRange { start, end } => {
                        for (j, s) in [start, end].into_iter().enumerate() {
                            if j == 1 {
                                ui.label(RichText::new("and").color(DIM));
                            }
                            let ok = parse_hhmm(s).is_some();
                            ui.add(
                                egui::TextEdit::singleline(s)
                                    .desired_width(56.0)
                                    .text_color(if ok { WHITE } else { BAD })
                                    .hint_text("HH:MM"),
                            );
                        }
                    }
                    Trigger::AppRunning { exe } => {
                        ui.add(egui::TextEdit::singleline(exe).desired_width(170.0).hint_text("game.exe"));
                        egui::ComboBox::from_id_salt(("procs", r.id))
                            .width(120.0)
                            .selected_text(RichText::new("Running…").color(DIM))
                            .show_ui(ui, |ui| {
                                if self.procs.is_empty() {
                                    let mut p: Vec<String> = sys::processes().into_iter().filter(|p| p.ends_with(".exe")).collect();
                                    p.sort();
                                    self.procs = p;
                                }
                                for p in &self.procs {
                                    if ui.selectable_label(false, p).clicked() {
                                        *exe = p.clone();
                                    }
                                }
                            });
                    }
                }
            });
            if !ui.ctx().any_popup_open() {
                self.procs.clear();
            }
            ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(vec2(46.0, 24.0), Layout::left_to_right(Align::Center), |ui| caption(ui, "Then"));
                let kind = match r.action {
                    Action::UseSetup { .. } => 0,
                    Action::UseProfile { .. } => 1,
                    Action::Bypass { .. } => 2,
                    Action::Strength { .. } => 3,
                };
                let mut k = kind;
                let names = ["Use setup", "Use profile", "Bypass / force EQ", "Correction strength"];
                let options = action_options(setups.first().map(|s| s.0), profiles.first().map(|p| p.0));
                egui::ComboBox::from_id_salt(("act", r.id))
                    .width(170.0)
                    .selected_text(names[k])
                    .show_ui(ui, |ui| {
                        for (v, l) in names.iter().enumerate() {
                            ui.add_enabled_ui(options[v].is_some(), |ui| ui.selectable_value(&mut k, v, *l))
                                .inner
                                .on_disabled_hover_text(if v == 0 {
                                    "Save an output setup in Output EQ first."
                                } else {
                                    "Add an output profile first."
                                });
                        }
                    });
                if k != kind
                    && let Some(action) = &options[k]
                {
                    r.action = action.clone();
                }
                let target_combo = |ui: &mut Ui, t: &mut Target, salt: (&str, u64)| {
                    let label = |t: &Target| match t {
                        Target::Global if auto => "Windows output".to_string(),
                        Target::Global if per_device => "Default".to_string(),
                        Target::Global => "All devices".to_string(),
                        Target::Mic(_) => "Choose output…".into(),
                        Target::Device(id) if id.trim().is_empty() => "Choose output…".into(),
                        Target::Device(id) => devices
                            .iter()
                            .find(|d| &d.id == id)
                            .map(|d| d.label())
                            .unwrap_or_else(|| id.clone()),
                    };
                    ui.label(RichText::new("on").color(DIM));
                    egui::ComboBox::from_id_salt(salt)
                        .width(200.0)
                        .selected_text(label(t))
                        .show_ui(ui, |ui| {
                            ui.selectable_value(t, Target::Global, label(&Target::Global));
                            if per_device {
                                for d in devices.iter().filter(|d| d.active) {
                                    ui.selectable_value(t, Target::Device(d.id.clone()), d.label());
                                }
                            }
                        });
                };
                match &mut r.action {
                    Action::UseSetup { target, setup } => {
                        let name = setups
                            .iter()
                            .find(|s| s.0 == *setup)
                            .map(|s| s.1.clone())
                            .unwrap_or("Missing setup".into());
                        egui::ComboBox::from_id_salt(("setup", r.id))
                            .width(170.0)
                            .selected_text(name)
                            .show_ui(ui, |ui| {
                                if setups.is_empty() {
                                    ui.label("Save a setup in Output EQ first.");
                                }
                                for (id, n) in &setups {
                                    ui.selectable_value(setup, *id, n);
                                }
                            });
                        target_combo(ui, target, ("tgt", r.id));
                    }
                    Action::UseProfile { target, profile } => {
                        let name = self
                            .st
                            .profile(*profile)
                            .filter(|p| !p.mic)
                            .map_or("Missing profile", |p| p.name.as_str());
                        egui::ComboBox::from_id_salt(("prof", r.id))
                            .width(170.0)
                            .selected_text(name)
                            .show_ui(ui, |ui| {
                                if profiles.is_empty() {
                                    ui.label("Add an output profile first.");
                                }
                                for (id, n) in &profiles {
                                    ui.selectable_value(profile, *id, n);
                                }
                            });
                        target_combo(ui, target, ("tgt", r.id));
                    }
                    Action::Bypass { on } => {
                        segmented(ui, on, &[(true, "Bypass EQ"), (false, "Force EQ on")], accent);
                    }
                    Action::Strength { target, value } => {
                        ui.allocate_ui_with_layout(vec2(220.0, 26.0), Layout::left_to_right(Align::Center), |ui| {
                            let mut v = *value * 100.0;
                            if hslider(ui, &mut v, 0.0..=150.0, VIOLET, Some(100.0), "Correction strength", |v| {
                                format!("{v:.0} %")
                            })
                            .changed()
                            {
                                *value = v / 100.0;
                            }
                        });
                        target_combo(ui, target, ("tgt", r.id));
                    }
                }
            });
            if let Some(reason) = action_issue(&self.st, &r.action) {
                ui.label(RichText::new(format!("Rule inactive. {reason}")).color(WARN));
            }
        });
        op
    }
}

enum RuleOp {
    None,
    Remove,
    Up,
    Down,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actions_require_available_output_choices() {
        let mut state = State::default();
        let target = Target::Global;
        let night = state.find_profile("late night").unwrap();
        assert_eq!(template_profile(&state, &target, "Late Night"), Some(night));
        let setup = state.add_setup(&target, "Studio");
        let options = action_options(Some(setup), Some(night));
        assert!(
            options
                .iter()
                .all(|a| a.as_ref().is_some_and(|action| action_issue(&state, action).is_none()))
        );
        state.profiles.retain(|p| p.mic);
        assert_eq!(template_profile(&state, &target, "late night"), None);
        let options = action_options(None, None);
        assert!(options[0].is_none() && options[1].is_none());
        assert!(options[2].is_some() && options[3].is_some());
    }
}
