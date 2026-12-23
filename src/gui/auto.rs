//! Input and output routing UI. The Windows endpoint ID is stable across display name
//! changes. The device label is only for display and initial model matching.
use super::{App, Page, theme::*};
use eframe::egui::{self, Align, Layout, RichText, Ui, vec2};
use equinox::devices;
use equinox::model::{Mode, Target};

impl App {
    pub(super) fn clear_eq_selection(&mut self) {
        self.sel_band = None;
        self.drag_band = None;
        self.ctx_band = None;
        self.setup_rename = None;
        self.show_saved = false;
    }

    pub(super) fn follow_windows(&mut self) {
        let next = devices::output_target(Mode::Auto, &self.devices);
        if self.target != next {
            self.target = next;
            self.clear_eq_selection();
            if self.aeq.open {
                self.aeq.close();
            }
        }
    }

    fn setup_choice(&mut self, ui: &mut Ui, id: &str, label: &str, width: f32) {
        let mic = self.page == Page::Mic;
        let target = if mic { Target::Mic(id.into()) } else { Target::Device(id.into()) };
        let selected = self.st.active_setup_for(&target);
        let custom = mic
            && self
                .st
                .mic(id)
                .is_some_and(|m| m.active_setup.is_none() && m.chain != equinox::model::Chain::FLAT);
        let using_custom = custom && self.st.auto_input(id).is_none();
        let fallback = if using_custom { "Manual EQ" } else { "Flat · choose setup" };
        let title = selected
            .and_then(|sid| self.st.setup(sid))
            .map(|s| s.name.as_str())
            .unwrap_or(fallback)
            .to_owned();
        let mut restore = false;
        let mut next = None;
        egui::ComboBox::from_id_salt(("auto-setup", mic, id))
            .width(width)
            .truncate()
            .selected_text(
                RichText::new(&title)
                    .color(if selected.is_some() { accent_text(self.accent) } else { TEXT })
                    .family(semibold()),
            )
            .show_ui(ui, |ui| {
                ui.set_min_width(width - 12.0);
                if custom && ui.selectable_label(using_custom, "Manual EQ").clicked() {
                    restore = true;
                    ui.close();
                }
                if ui
                    .selectable_label(!using_custom && selected.is_none(), "Flat · no setup")
                    .clicked()
                {
                    next = Some(None);
                    ui.close();
                }
                ui.separator();
                for setup in self.st.setups.iter().filter(|s| s.mic == mic) {
                    if ui.selectable_label(selected == Some(setup.id), &setup.name).clicked() {
                        next = Some(Some(setup.id));
                        ui.close();
                    }
                }
            })
            .response
            .on_hover_text(format!("{label} → {title}"));
        if restore || next.is_some() {
            if restore {
                self.st.auto_inputs.retain(|d| !d.id.eq_ignore_ascii_case(id));
            } else {
                self.st.assign(&target, label, next.flatten());
            }
            if self.target == target {
                self.clear_eq_selection();
            }
            self.notify(format!("Remembered for {label}"), false);
        }
    }

    pub(super) fn current_device_row(&mut self, ui: &mut Ui) {
        let mic = self.page == Page::Mic;
        let current = if mic {
            devices::current_input(&self.mics)
        } else {
            devices::current_output(&self.devices)
        };
        let Some(d) = current else {
            return;
        };
        let (id, label, enabled) = (d.id.clone(), d.label(), d.apo);
        ui.add_space(5.0);
        egui::Frame::new()
            .fill(CARD)
            .corner_radius(10)
            .inner_margin(egui::Margin::symmetric(12, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let width = ui.available_width();
                    let menu = (width * 0.42).clamp(170.0, 300.0);
                    let (dot, _) = ui.allocate_exact_size(vec2(8.0, 8.0), egui::Sense::hover());
                    ui.painter()
                        .circle_filled(dot.center(), 3.5, if enabled { self.accent } else { WARN });
                    if width > 630.0 {
                        caption(ui, if mic { "Windows input" } else { "Windows output" });
                    }
                    ui.add_sized(
                        [ui.available_width() - menu - 36.0, 26.0],
                        egui::Label::new(RichText::new(&label).color(WHITE).size(14.0)).truncate(),
                    )
                    .on_hover_text(&label);
                    ui.label(RichText::new("→").color(DIM));
                    self.setup_choice(ui, &id, &label, menu);
                });
            });
    }

    pub(super) fn assignment_modal(&mut self, ctx: &egui::Context) {
        if !self.assignments_open {
            return;
        }
        let mic = self.page == Page::Mic;
        let resp = egui::Modal::new(egui::Id::unique(("auto-assignments", mic)))
            .frame(egui::Frame::new().fill(CARD).corner_radius(16).inner_margin(22.0))
            .show(ctx, |ui| {
                ui.set_width(620.0);
                heading(ui, "Assign setups");
                ui.add_space(4.0);
                ui.label(
                    RichText::new(
                        if mic {
                            "Auto follows the default Windows input. Pick a setup once for each microphone. Existing microphone EQ stays in use until you choose a setup."
                        } else {
                            "Auto follows the default Windows output. Pick a setup once for each device. Unmatched outputs start flat."
                        },
                    )
                    .color(TEXT),
                );
                ui.add_space(10.0);
                let (devices, links) = if mic {
                    (&self.mics, &self.st.auto_inputs)
                } else {
                    (&self.devices, &self.st.auto_outputs)
                };
                let mut rows: Vec<_> = devices
                    .iter()
                    .filter(|d| d.capture == mic)
                    .map(|d| (d.id.clone(), d.label(), d.default && d.active, d.active, d.apo))
                    .collect();
                for link in links {
                    if !rows.iter().any(|r| r.0.eq_ignore_ascii_case(&link.id)) {
                        rows.push((
                            link.id.clone(),
                            if link.name.is_empty() { link.id.clone() } else { link.name.clone() },
                            false,
                            false,
                            false,
                        ));
                    }
                }
                if rows.is_empty() {
                    let message = if mic { "Connect a microphone to assign a setup." } else { "Connect a playback device to assign a setup." };
                    ui.label(RichText::new(message).color(DIM));
                }
                egui::ScrollArea::vertical()
                    .id_salt(("auto-device-list", mic))
                    .max_height(340.0)
                    .show(ui, |ui| {
                        for (id, label, current, active, apo) in rows {
                            ui.separator();
                            ui.horizontal(|ui| {
                                ui.allocate_ui_with_layout(vec2(308.0, 48.0), Layout::top_down(Align::Min), |ui| {
                                    ui.spacing_mut().item_spacing.y = 2.0;
                                    ui.add(egui::Label::new(RichText::new(&label).family(semibold()).size(14.0).color(WHITE)).truncate())
                                        .on_hover_text(&label);
                                    let (status, color) = match (current, active, apo) {
                                        (_, false, _) => ("Disconnected", DIM),
                                        (true, _, true) => ("Windows default", accent_text(self.accent)),
                                        (true, _, false) => ("Windows default · EQ not enabled", WARN),
                                        (_, _, false) => ("EQ not enabled", WARN),
                                        _ => ("Connected", DIM),
                                    };
                                    ui.label(RichText::new(status).size(12.0).color(color));
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    self.setup_choice(ui, &id, &label, 270.0)
                                });
                            });
                        }
                    });
                ui.separator();
                ui.add_space(6.0);
                ui.label(
                    RichText::new(
                        if mic {
                            "Select Manual to return to your per-microphone settings. Output assignments stay the same."
                        } else {
                            "Headphones sharing one analog jack appear as one device. Use the sidebar to change the setup for that jack."
                        },
                    )
                    .size(12.5)
                    .color(DIM),
                );
                ui.add_space(8.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if primary(ui, self.accent, "Done").clicked() {
                        self.assignments_open = false;
                    }
                });
            });
        if resp.should_close() {
            self.assignments_open = false;
        }
    }
}
