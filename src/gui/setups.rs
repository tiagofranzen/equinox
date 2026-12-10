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
        let target = if self.target.is_mic() || self.st.owns_chain(&self.target) {
            self.target.clone()
        } else {
            Target::Global
        };
        let mic = target.is_mic();
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            ui.add_space(14.0);
            caption(ui, if mic { "Microphone setups" } else { "Output setups" });
        });
        ui.add_space(4.0);

        let active = self.st.active_setup_for(&target).filter(|id| self.st.setups.iter().any(|x| x.id == *id && x.mic == mic));
        let active_name = active.and_then(|id| self.st.setups.iter().find(|x| x.id == id)).map(|x| x.name.clone());

        let count = self.st.setups.iter().filter(|x| x.mic == mic).count();
        let mut act = None;
        ui.horizontal(|ui| {
            ui.add_space(14.0);
            if primary(ui, accent, "+ New setup")
                .on_hover_text(if mic {
                    "A new setup, starting as a copy of this microphone's current sound"
                } else {
                    "A new setup, starting as a copy of the current output sound"
                })
                .clicked()
            {
                act = Some("new");
            }
        });
        ui.add_space(4.0);

        ui.horizontal_wrapped(|ui| {
            ui.add_space(14.0);
            ui.label(RichText::new("Changes save automatically").size(11.5).color(FAINT));
        });
        ui.add_space(4.0);
        // Toolbar: duplicate, rename, delete (with a setup selected), then import / export.
        ui.horizontal_wrapped(|ui| {
            ui.add_space(8.0);
            ui.spacing_mut().item_spacing.x = 6.0;
            let icon = |ui: &mut Ui, glyph: &str, tip: &str| flat(ui, RichText::new(glyph).size(15.0).color(DIM)).on_hover_text(tip).clicked();
            let text_btn = |ui: &mut Ui, label: &str, tip: &str| flat(ui, RichText::new(label).size(12.5).color(DIM)).on_hover_text(tip).clicked();
            if active.is_none() {
                ui.label(RichText::new("Select a setup to duplicate, rename or delete it").size(11.5).color(FAINT));
            }
            if active.is_some() {
                if icon(ui, "⧉", "Duplicate") {
                    act = Some("duplicate");
                }
                if icon(ui, "✎", "Rename") {
                    act = Some("rename");
                }
                if count > 1 && icon(ui, "🗑", "Delete setup (Ctrl+Z brings it back)") {
                    act = Some("delete");
                }
            }
            if text_btn(ui, "Import", "Import a setup file (.json) with its profile and headphone correction") {
                act = Some("import");
            }
            if active.is_some() && text_btn(ui, "Export", "Export this setup as a file you can share or back up") {
                act = Some("export");
            }
        });
        ui.add_space(6.0);

        let items: Vec<(u64, String)> = self.st.setups.iter().filter(|x| x.mic == mic).map(|x| (x.id, x.name.clone())).collect();
        let mut pick = None;
        let mut duplicate = None;
        let mut remove = None;
        let mut start_rename = None;
        let mut commit_rename: Option<(u64, Option<String>)> = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).max_height(ui.available_height() - 40.0).show(ui, |ui| {
            for (id, name) in &items {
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
                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width() - 6.0, 34.0), Sense::click());
                let painter = ui.painter();
                if selected {
                    painter.rect(rect, 8.0, accent.gamma_multiply(0.14), Stroke::new(1.0, accent.gamma_multiply(0.8)), egui::StrokeKind::Inside);
                } else if resp.hovered() {
                    painter.rect(rect, 8.0, RAISED, Stroke::new(1.0, FAINT), egui::StrokeKind::Inside);
                }
                let text_rect = rect.shrink2(vec2(12.0, 0.0));
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(text_rect)
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                    |ui| {
                        ui.add(
                            egui::Label::new(RichText::new(name).size(13.5).color(if selected { WHITE } else { TEXT }))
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
                    if count > 1 && ui.button("Remove").clicked() {
                        remove = Some(id);
                        ui.close();
                    }
                });
                resp.on_hover_text(format!("{name}\nClick to switch. Right-click for more."));
            }
            if items.is_empty() {
                ui.label(
                    RichText::new(if mic {
                        "Save this microphone's sound with +, for example one for calls and one for recording."
                    } else {
                        "Save your current sound with +, for example one per pair of headphones or your speakers."
                    })
                    .size(12.0)
                    .color(DIM),
                );
            }
        });

        if let Some((id, new_name)) = commit_rename {
            if let Some(new) = new_name
                && let Some(x) = self.st.setups.iter_mut().find(|x| x.id == id)
            {
                x.name = new;
            }
            self.setup_rename = None;
        }
        if let Some(id) = pick {
            self.st.apply_setup(&target, id);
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
                let name = self.st.setups.iter().find(|x| x.id == id).map(|x| x.name.clone()).unwrap_or_default();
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
        let mic = target.is_mic();
        if self.st.active_setup_for(target) == Some(id)
            && let Some(next) = self.st.setups.iter().find(|x| x.mic == mic && x.id != id).map(|x| x.id)
        {
            self.st.apply_setup(target, next);
            self.sel_band = None;
        }
        self.st.delete_setup(id);
    }

    fn import_setup_file(&mut self, target: &Target) {
        let Some(path) = rfd::FileDialog::new().add_filter("Equinox setup", &["json"]).add_filter("All files", &["*"]).pick_file() else {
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
