//! Side bar of saved setups: each one is a whole output sound (profile,
//! headphone correction, strength, preamp, balance, and its own EQ curve).
//! Pick one to switch to it. Edits save into the active setup automatically
//! (Ctrl+Z undoes); presets are only starting points copied into a setup.

use eframe::egui::{self, RichText, Sense, Stroke, Ui, vec2};

use equinox::model::Target;

use super::App;
use super::theme::*;

impl App {
    pub fn setups_panel(&mut self, ui: &mut Ui) {
        let accent = self.accent;
        // Output setups follow the active output chain (per-device when detached,
        // otherwise global); microphone setups follow the selected microphone.
        let target = self.st.owner(&self.target);
        let mic = target.is_mic();
        let items: Vec<_> = self
            .st
            .setups
            .iter()
            .filter(|x| x.mic == mic)
            .map(|x| {
                let subtitle = x
                    .chain
                    .correction
                    .as_ref()
                    .map(|c| c.name.clone())
                    .or_else(|| {
                        x.chain
                            .profile
                            .and_then(|id| self.st.profile(id))
                            .map(|p| if p.private { "Custom EQ".to_string() } else { p.name.clone() })
                    })
                    .unwrap_or_else(|| "Flat".into());
                (x.id, x.name.clone(), subtitle)
            })
            .collect();
        ui.add_space(16.0);
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            let kind = if mic { "Input" } else { "Output" };
            caption(ui, &format!("{kind} · {}", items.len()));
        });
        ui.add_space(4.0);
        let active = self
            .st
            .active_setup_for(&target)
            .filter(|id| self.st.setups.iter().any(|x| x.id == *id && x.mic == mic));
        let active_name = active
            .and_then(|id| self.st.setups.iter().find(|x| x.id == id))
            .map(|x| x.name.clone());

        let mut act = None;
        ui.horizontal(|ui| {
            ui.add_space(4.0);
            ui.spacing_mut().button_padding.x = 8.0;
            ui.spacing_mut().item_spacing.x = 4.0;
            if primary(ui, accent, "+ New setup")
                .on_hover_text("Save a copy of the current sound and switch to it")
                .clicked()
            {
                act = Some("new");
            }
            ui.menu_button("•••", |ui| {
                ui.set_min_width(166.0);
                if active.is_some() {
                    for (label, action) in [("Duplicate", "duplicate"), ("Rename", "rename"), ("Delete setup", "delete")] {
                        if ui.button(label).clicked() {
                            act = Some(action);
                            ui.close();
                        }
                    }
                    ui.separator();
                }
                if ui.button("Import setup…").clicked() {
                    act = Some("import");
                    ui.close();
                }
                if active.is_some() && ui.button("Back up setup (.json)…").clicked() {
                    act = Some("export");
                    ui.close();
                }
            })
            .response
            .on_hover_text("Setup actions and backup");
        });
        ui.add_space(4.0);
        ui.separator();
        let mut pick = None;
        let mut duplicate = None;
        let mut remove = None;
        let mut start_rename = None;
        let mut commit_rename: Option<(u64, Option<String>)> = None;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .max_height(ui.available_height() - 40.0)
            .show(ui, |ui| {
                for (id, name, subtitle) in &items {
                    let id = *id;
                    let selected = active == Some(id);
                    if let Some((rid, buf)) = &mut self.setup_rename
                        && *rid == id
                    {
                        let r = ui.add(egui::TextEdit::singleline(buf).desired_width(ui.available_width() - 12.0));
                        r.request_focus();
                        let (enter, esc) = ui.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
                        if esc {
                            commit_rename = Some((id, None));
                        } else if enter || r.lost_focus() {
                            let new = buf.trim().to_string();
                            commit_rename = Some((id, (!new.is_empty()).then_some(new)));
                        }
                        continue;
                    }
                    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width() - 6.0, 54.0), Sense::click());
                    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListBoxOption, true, selected, name));
                    let painter = ui.painter();
                    if selected {
                        painter.rect(
                            rect,
                            8.0,
                            accent.gamma_multiply(0.14),
                            Stroke::new(1.0, accent.gamma_multiply(0.8)),
                            egui::StrokeKind::Inside,
                        );
                    } else if resp.hovered() {
                        painter.rect(rect, 8.0, RAISED, Stroke::new(1.0, FAINT), egui::StrokeKind::Inside);
                    }
                    if resp.has_focus() {
                        painter.rect_stroke(rect, 8.0, Stroke::new(1.5, accent), egui::StrokeKind::Inside);
                    }
                    let text_rect = rect.shrink2(vec2(12.0, 6.0));
                    ui.scope_builder(
                        egui::UiBuilder::new()
                            .max_rect(text_rect)
                            .layout(egui::Layout::top_down(egui::Align::Min)),
                        |ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.add(
                                egui::Label::new(RichText::new(name).size(14.0).family(semibold()).color(if selected {
                                    WHITE
                                } else {
                                    TEXT
                                }))
                                .truncate()
                                .selectable(false),
                            );
                            ui.add(
                                egui::Label::new(RichText::new(subtitle).size(12.0).color(if selected {
                                    accent_text(accent)
                                } else {
                                    DIM
                                }))
                                .truncate()
                                .selectable(false),
                            );
                        },
                    );
                    if resp.clicked() {
                        pick = Some(id);
                    }
                    resp.context_menu(|ui| {
                        if ui.button("Duplicate").clicked() {
                            duplicate = Some(id);
                            ui.close();
                        }
                        if ui.button("Rename").clicked() {
                            start_rename = Some((id, name.clone()));
                            ui.close();
                        }
                        if ui.button("Delete setup").clicked() {
                            remove = Some(id);
                            ui.close();
                        }
                    });
                    resp.on_hover_text(format!("{name}\nClick to switch. Right-click for more."));
                }
                if items.is_empty() {
                    ui.label(
                        RichText::new(if mic {
                            "Use + New setup to save a sound for calls or recording. Import a setup from •••."
                        } else {
                            "Use + New setup to save your sound for headphones or speakers. Import a setup from •••."
                        })
                        .size(12.5)
                        .color(DIM),
                    );
                }
            });

        if let Some((id, new_name)) = commit_rename {
            self.setup_rename = None;
            if let Some(new) = new_name
                && let Err(e) = self.st.rename_setup(id, &new)
            {
                self.setup_rename = Some((id, new));
                self.notify(e, true);
            }
        }
        if let Some(id) = pick {
            if self.st.is_auto(&target) {
                let name = self.target_name(&target);
                self.st.assign(&target, &name, Some(id));
                self.notify(format!("Setup remembered for {name}"), false);
            } else {
                self.st.apply_setup(&target, id);
            }
            self.sel_band = None;
        }
        if let Some(id) = duplicate
            && let Some(nid) = self.st.duplicate_setup(&target, id)
        {
            let name = self.st.setup(nid).map(|x| x.name.clone()).unwrap_or_default();
            self.setup_rename = Some((nid, name));
            self.sel_band = None;
        }
        if let Some(r) = start_rename {
            self.setup_rename = Some(r);
        }
        if let Some(id) = remove {
            self.remove_setup(&target, id);
        }
        match act {
            Some("new") => {
                let n = self.st.setups.iter().filter(|x| x.mic == mic).count() + 1;
                let id = self.st.add_setup(&target, &format!("Setup {n}"));
                let name = self
                    .st
                    .setups
                    .iter()
                    .find(|x| x.id == id)
                    .map(|x| x.name.clone())
                    .unwrap_or_default();
                self.setup_rename = Some((id, name));
            }
            Some("duplicate") => {
                if let Some(id) = active
                    && let Some(nid) = self.st.duplicate_setup(&target, id)
                {
                    let name = self.st.setup(nid).map(|x| x.name.clone()).unwrap_or_default();
                    self.setup_rename = Some((nid, name));
                    self.sel_band = None;
                }
            }
            Some("rename") => {
                if let (Some(id), Some(name)) = (active, active_name) {
                    self.setup_rename = Some((id, name));
                }
            }
            Some("delete") => {
                if let (Some(id), Some(name)) = (active, active_name) {
                    self.remove_setup(&target, id);
                    self.notify(format!("Deleted {name}"), false);
                }
            }
            Some("import") => self.import_setup_file(&target),
            Some("export") => self.export_setup_file(&target),
            _ => {}
        }
    }

    /// Delete a setup; if it was the active one, switch to another first.
    fn remove_setup(&mut self, target: &Target, id: u64) {
        self.st.remove_setup(target, id);
        self.sel_band = None;
    }

    fn import_setup_file(&mut self, target: &Target) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Equinox setup", &["json"])
            .add_filter("All files", &["*"])
            .pick_file()
        else {
            return;
        };
        match std::fs::read_to_string(&path) {
            Ok(text) => match self.st.import_setup(target, &text) {
                Ok(_) => {
                    self.sel_band = None;
                    self.notify("Setup imported", false);
                }
                Err(e) => self.notify(e, true),
            },
            Err(e) => self.notify(format!("couldn't read file: {e}"), true),
        }
    }

    fn export_setup_file(&mut self, target: &Target) {
        let Some(id) = self.st.active_setup_for(target) else { return };
        let Some(name) = self.st.setups.iter().find(|x| x.id == id).map(|x| x.name.clone()) else {
            return;
        };
        let Some(json) = self.st.export_setup(id) else { return };
        let Some(path) = rfd::FileDialog::new()
            .set_file_name(format!("{name}.setup.json"))
            .add_filter("Equinox setup", &["json"])
            .save_file()
        else {
            return;
        };
        match std::fs::write(&path, json) {
            Ok(()) => self.notify(format!("Exported to {}", path.display()), false),
            Err(e) => self.notify(format!("couldn't write: {e}"), true),
        }
    }
}
