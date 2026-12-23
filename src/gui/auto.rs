//! Output routing UI. The Windows endpoint ID is stable across display name
//! changes. The device label is only for display and initial model matching.
use super::{App, theme::*};
use eframe::egui::{self, Align, Layout, RichText, Ui, vec2};
use equinox::devices;
use equinox::model::{Mode, Target};

impl App {
    pub(super) fn follow_windows(&mut self) {
        let next = devices::output_target(Mode::Auto, &self.devices);
        if self.target != next {
            self.target = next;
            self.sel_band = None;
            self.drag_band = None;
            self.ctx_band = None;
            self.setup_rename = None;
            self.show_saved = false;
            if self.aeq.open {
                self.aeq.close();
            }
        }
    }

    fn output_choice(&mut self, ui: &mut Ui, id: &str, label: &str, width: f32) {
        let current = self.st.auto_setup(id);
        let selected = current.map(|s| s.id);
        let title = current.map(|s| s.name.as_str()).unwrap_or("Flat · choose setup").to_string();
        let mut next = None;
        egui::ComboBox::from_id_salt(("auto-setup", id))
            .width(width)
            .truncate()
            .selected_text(
                RichText::new(&title)
                    .color(if selected.is_some() { self.accent } else { TEXT })
                    .family(semibold()),
            )
            .show_ui(ui, |ui| {
                ui.set_min_width(width - 12.0);
                if ui.selectable_label(selected.is_none(), "Flat · no setup").clicked() {
                    next = Some(None);
                    ui.close();
                }
                ui.separator();
                for setup in self.st.setups.iter().filter(|s| !s.mic) {
                    if ui.selectable_label(selected == Some(setup.id), &setup.name).clicked() {
                        next = Some(Some(setup.id));
                        ui.close();
                    }
                }
            })
            .response
            .on_hover_text(format!("{label} → {title}"));
        if let Some(next) = next {
            self.st.assign_output(id, label, next);
            if self.target == Target::Device(id.into()) {
                self.sel_band = None;
                self.drag_band = None;
                self.show_saved = false;
            }
            self.notify(format!("Remembered for {label}"), false);
        }
    }

    pub(super) fn current_output_row(&mut self, ui: &mut Ui) {
        let Some(d) = devices::current_output(&self.devices) else {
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
                        caption(ui, "Windows output");
                    }
                    ui.add_sized(
                        [ui.available_width() - menu - 36.0, 26.0],
                        egui::Label::new(RichText::new(&label).color(WHITE).size(14.0)).truncate(),
                    )
                    .on_hover_text(&label);
                    ui.label(RichText::new("→").color(DIM));
                    self.output_choice(ui, &id, &label, menu);
                });
            });
    }

    pub(super) fn assignment_modal(&mut self, ctx: &egui::Context) {
        if !self.assignments_open {
            return;
        }
        let resp = egui::Modal::new(egui::Id::unique("auto-outputs"))
            .frame(egui::Frame::new().fill(CARD).corner_radius(16).inner_margin(22.0))
            .show(ctx, |ui| {
                ui.set_width(620.0);
                heading(ui, "Assign setups");
                ui.add_space(4.0);
                ui.label(
                    RichText::new(
                        "Auto follows the default Windows output. Pick a setup once for each device. Unmatched outputs start flat.",
                    )
                    .color(TEXT),
                );
                ui.add_space(10.0);
                let mut rows: Vec<_> = self
                    .devices
                    .iter()
                    .filter(|d| !d.capture)
                    .map(|d| (d.id.clone(), d.label(), d.default && d.active, d.active, d.apo))
                    .collect();
                for link in &self.st.auto_outputs {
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
                    ui.label(RichText::new("Connect a playback device to assign a setup.").color(DIM));
                }
                egui::ScrollArea::vertical()
                    .id_salt("auto-output-list")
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
                                        (true, _, true) => ("Windows default", self.accent),
                                        (true, _, false) => ("Windows default · EQ not enabled", WARN),
                                        (_, _, false) => ("EQ not enabled", WARN),
                                        _ => ("Connected", DIM),
                                    };
                                    ui.label(RichText::new(status).size(12.0).color(color));
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    self.output_choice(ui, &id, &label, 270.0)
                                });
                            });
                        }
                    });
                ui.separator();
                ui.add_space(6.0);
                ui.label(
                    RichText::new(
                        "Headphones sharing one analog jack appear as one device. Use the sidebar to change the setup for that jack.",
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
