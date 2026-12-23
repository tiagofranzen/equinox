//! Equalizer and Microphone pages (one editor, pointed at an output or at a
//! microphone): device targets, smart banners, graph, simple/advanced controls,
//! correction and level cards, and the AutoEq and microphone library browsers.

use eframe::egui::{self, Align, Color32, Layout, RichText, Sense, Stroke, Ui, vec2};
use equinox::dsp::fmt_db;
use equinox::engine;
use equinox::eqtext;
use equinox::model::{Action, BALANCE_LIMIT, Band, Correction, FilterKind, Mode, PREAMP_MIN, Profile, Target, Tone, preamp_max};
use equinox::monitor::Monitor;

use super::App;
use super::theme::*;

// Enter on a result already generates a click. Only a search-box submission
// may fall back to the first match (single-line edits surrender focus on Enter).
fn correction_pick<T>(search: &egui::Response, picked: Option<T>, first: Option<T>) -> Option<T> {
    if picked.is_none() && (search.has_focus() || search.lost_focus()) && search.ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
        first
    } else {
        picked
    }
}

enum Banner {
    GetApo,
    /// Not hooked and not installed on the output: both steps in one callout.
    Setup(String, String),
    Hook,
    InstallOn(String, String),
    Rule(u64),
    Download(u64),
    Following(String),
    Suggest(String, equinox::autoeq::Entry),
    SuggestMic(String, equinox::miclib::Mic),
    /// A newer release is out.
    Update(equinox::update::Release),
    /// Windows Voice Clarity is running on this microphone instead of the EQ.
    Enhancement(String, String),
    /// "Equinox" isn't in Sound settings' Audio enhancements yet.
    Pack,
}

impl App {
    pub fn eq_page(&mut self, ui: &mut Ui) {
        let mic = self.page == super::Page::Mic;
        // Keep the selected target meaningful for the current mode.
        if !mic && self.st.mode == Mode::Global {
            self.target = Target::Global;
        }
        if mic {
            self.mic_row(ui);
            if !self.target.is_mic() {
                return self.no_microphones(ui);
            }
            if self.st.input_auto {
                self.current_device_row(ui);
            }
        } else {
            self.target_row(ui);
            if self.st.mode == Mode::Auto {
                self.current_device_row(ui);
            }
        }
        ui.add_space(8.0);
        if !mic && self.st.mode == Mode::Auto && !matches!(self.target, Target::Device(_)) {
            ui.add_space(62.0);
            ui.vertical_centered(|ui| {
                heading(ui, "Waiting for a Windows playback device");
                ui.label(RichText::new("Connect an output or select one in Windows Sound. Your assignments are saved.").color(DIM));
            });
            return;
        }
        self.banners(ui);
        let overridden = self.live().chain(&self.target) != self.st.chain(&self.target);
        if overridden {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Automation overrides the saved EQ").color(self.accent));
                segmented(ui, &mut self.show_saved, &[(false, "Live EQ"), (true, "Edit saved")], self.accent);
            });
        } else {
            self.show_saved = false;
        }

        let compact = ui.available_width() < 962.0;
        let avail = ui.available_height();
        // The microphone's Input card has two more rows than the Output card.
        let auto_h = (avail - if mic { 336.0 } else { 318.0 }).clamp(220.0, 560.0);
        let max_h = (avail - 200.0).max(160.0);
        let graph_h = if self.graph_h > 0.0 { self.graph_h } else { auto_h }.clamp(160.0, max_h);
        self.graph(ui, graph_h);

        // Splitter between the graph and the controls.
        let (bar, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 12.0), Sense::click_and_drag());
        splitter_grip(ui, &resp, bar, false, self.accent);
        if resp.dragged() {
            self.graph_h = (graph_h + resp.drag_delta().y).clamp(160.0, max_h);
        }
        if resp.double_clicked() {
            self.graph_h = 0.0;
        }
        if resp.drag_stopped() || resp.double_clicked() {
            self.st.settings.graph_h = self.graph_h;
        }

        // A narrow or short window must keep all controls reachable, even
        // with a large sidebar, multiple notices, or a tall graph.
        if compact || ui.available_height() < 282.0 {
            egui::ScrollArea::vertical()
                .id_salt("compact-editor")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    card().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.set_min_height(244.0);
                        self.controls(ui);
                    });
                    if ui.available_width() >= 710.0 {
                        ui.columns(2, |cols| {
                            self.correction_card(&mut cols[0]);
                            self.output_card(&mut cols[1]);
                        });
                    } else {
                        self.correction_card(ui);
                        self.output_card(ui);
                    }
                });
            return;
        }

        let h = ui.available_height();
        let total_w = ui.available_width();
        let right_w = if self.right_w > 0.0 { self.right_w } else { 344.0 }.clamp(260.0, (total_w - 300.0).clamp(260.0, 620.0));
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let left_w = ui.available_width() - right_w - 12.0;
            ui.allocate_ui_with_layout(vec2(left_w, h), Layout::top_down(Align::Min), |ui| {
                card().show(ui, |ui| {
                    ui.set_min_size(vec2(ui.available_width(), h - 34.0));
                    self.controls(ui);
                });
            });
            // Splitter between the controls and the cards on the right.
            let (bar, resp) = ui.allocate_exact_size(vec2(12.0, h), Sense::click_and_drag());
            splitter_grip(ui, &resp, bar, true, self.accent);
            if resp.dragged() {
                self.right_w = (right_w - resp.drag_delta().x).clamp(260.0, (total_w - 300.0).clamp(260.0, 620.0));
            }
            if resp.double_clicked() {
                self.right_w = 0.0;
            }
            if resp.drag_stopped() || resp.double_clicked() {
                self.st.settings.right_w = self.right_w;
            }
            ui.allocate_ui_with_layout(vec2(right_w, h), Layout::top_down(Align::Min), |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("rightcol")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        self.correction_card(ui);
                        ui.add_space(8.0);
                        self.output_card(ui);
                    });
            });
        });
    }

    fn no_microphones(&mut self, ui: &mut Ui) {
        ui.add_space(60.0);
        ui.vertical_centered(|ui| {
            heading(
                ui,
                if self.st.input_auto {
                    "Waiting for a Windows input device"
                } else {
                    "No microphone found"
                },
            );
            ui.add_space(6.0);
            let message = match (self.st.input_auto, cfg!(windows)) {
                (true, true) => "Connect a microphone or choose a default input in Windows Sound. Your assignments are saved.",
                (false, true) => "Plug one in, or turn it on in Windows Sound settings, and it will show up here.",
                (_, false) => "Plug one in and it will show up here.",
            };
            ui.label(RichText::new(message).color(DIM));
        });
    }

    /// Microphone chips on the left, "Hear yourself" on the right.
    fn mic_row(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            // Easy Effects always processes the default microphone, so Linux has no mode to pick.
            if cfg!(windows) && segmented(ui, &mut self.st.input_auto, &[(false, "Manual"), (true, "Auto")], self.accent) {
                equinox::devices::link_new_inputs(&mut self.st, &self.mics);
                self.monitor = None;
                self.clear_eq_selection();
                self.sync_target();
            }
            if self.st.input_auto
                && ghost(ui, "Assign setups…")
                    .on_hover_text("Choose the setup for each Windows input device")
                    .clicked()
            {
                self.assignments_open = true;
            }
            let Target::Mic(sel) = self.target.clone() else { return };
            let listening = self.monitor.is_some();
            let meter = listening && ui.available_width() > 425.0;
            if !self.st.input_auto {
                let button_w = if meter { 300.0 } else { 170.0 };
                let chips_w = (ui.available_width() - button_w - 12.0).max(90.0);
                self.mic_choices(ui, &sel, chips_w);
            }
            self.monitor_controls(ui, &sel, listening, meter);
        });
        if let Some(e) = self.monitor.as_ref().and_then(|m| m.error()) {
            ui.label(RichText::new(e).size(11.5).color(BAD));
        }
    }

    fn mic_choices(&mut self, ui: &mut Ui, sel: &str, chips_w: f32) {
        egui::ScrollArea::horizontal()
            .id_salt("mics")
            .max_width(chips_w)
            .auto_shrink([false, true])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    // Plugged-in microphones, plus set-up ones and the one being shown.
                    let shown: Vec<_> = self
                        .mics
                        .iter()
                        .filter(|d| d.active || d.id == sel || self.st.mic(&d.id).is_some_and(|m| m.chain != equinox::model::Chain::FLAT))
                        .cloned()
                        .collect();
                    for d in &shown {
                        let shaped = self.st.mic(&d.id).is_some_and(|m| m.chain != equinox::model::Chain::FLAT);
                        let dot = if !d.apo {
                            WARN
                        } else if shaped {
                            self.accent
                        } else {
                            DIM
                        };
                        let label = format!("{}{}", if d.default { "▸ " } else { "" }, d.short());
                        let mut tip = d.label();
                        if d.default {
                            tip += "\nDefault microphone";
                        }
                        tip += if shaped { "\nHas its own EQ" } else { "\nNo EQ yet" };
                        if !d.apo {
                            tip += "\nEqualizer APO not installed on this microphone";
                        }
                        if !d.active {
                            tip += "\nUnplugged";
                        }
                        if chip(ui, d.id == sel, self.accent, &label, Some(dot)).on_hover_text(tip).clicked() {
                            self.mic_sel = Some(d.id.clone());
                            self.sel_band = None;
                        }
                    }
                    let others: Vec<_> = self.mics.iter().filter(|d| !shown.iter().any(|s| s.id == d.id)).cloned().collect();
                    if !others.is_empty() {
                        egui::ComboBox::from_id_salt("more-mics")
                            .selected_text(RichText::new(format!("+{} unplugged", others.len())).color(DIM))
                            .width(130.0)
                            .show_ui(ui, |ui| {
                                for d in others {
                                    if ui.selectable_label(false, d.label()).clicked() {
                                        self.mic_sel = Some(d.id.clone());
                                    }
                                }
                            });
                    }
                });
            });
    }

    fn monitor_controls(&mut self, ui: &mut Ui, sel: &str, listening: bool, meter: bool) {
        // "Hear yourself" needs the Windows audio session for now.
        if !cfg!(windows) {
            return;
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let label = if listening { "■  Stop listening" } else { "🎧  Hear yourself" };
                let text = RichText::new(label).size(13.0).family(semibold());
                let button = if listening {
                    egui::Button::new(text.color(Color32::BLACK)).fill(self.accent)
                } else {
                    egui::Button::new(text.color(WHITE)).fill(RAISED).stroke(Stroke::new(1.0, FAINT))
                };
                let resp = ui
                    .add(button.corner_radius(99).min_size(vec2(0.0, 30.0)))
                    .on_hover_text("Plays this microphone, EQ included, through your default output so you hear what others will.\nUse headphones: speakers feed back into the microphone.");
                if resp.clicked() {
                    self.monitor = if listening {
                        None
                    } else {
                        Some(Monitor::start(sel, self.st.settings.monitor_volume))
                    };
                }
                if meter && let Some(m) = &self.monitor {
                    // Level meter: green, amber close to full scale.
                    let (r, _) = ui.allocate_exact_size(vec2(110.0, 6.0), Sense::hover());
                    ui.painter().rect_filled(r, 3.0, Color32::from_rgb(24, 24, 27));
                    let db = 20.0 * self.mic_level.max(1e-5).log10();
                    let t = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
                    let fill = egui::Rect::from_min_size(r.min, vec2(r.width() * t, r.height()));
                    ui.painter().rect_filled(fill, 3.0, if db > -3.0 { WARN } else { GOOD });
                    if let Some(e) = m.error() {
                        ui.label(RichText::new("!").color(BAD)).on_hover_text(e);
                    }
                }
            });
    }

    fn target_row(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            // One sound for every output; per-device chains are Windows-only for now.
            if !cfg!(windows) {
                let out = self
                    .devices
                    .iter()
                    .find(|d| d.default)
                    .map(|d| format!("{}  {}", d.form.glyph(), d.label()))
                    .unwrap_or_default();
                ui.label(RichText::new(format!("Now playing on {out}")).color(DIM).size(12.5));
                return;
            }
            let mut mode = self.st.mode;
            if segmented(
                ui,
                &mut mode,
                &[(Mode::Global, "One sound"), (Mode::PerDevice, "Per device"), (Mode::Auto, "Auto")],
                self.accent,
            ) {
                self.st.mode = mode;
                equinox::devices::link_new_outputs(&mut self.st, &self.devices);
                self.target = equinox::devices::output_target(mode, &self.devices);
                self.sel_band = None;
                self.drag_band = None;
                self.setup_rename = None;
                self.show_saved = false;
            }
            ui.add_space(8.0);
            if self.st.mode == Mode::Auto {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ghost(ui, "Assign setups…")
                        .on_hover_text("Choose the setup for each Windows playback device")
                        .clicked()
                    {
                        self.assignments_open = true;
                    }
                    if ui.available_width() > 224.0 {
                        ui.label(RichText::new("Follows Windows output").color(DIM).size(12.5));
                    }
                });
                return;
            }
            if self.st.mode == Mode::Global {
                let out = self
                    .devices
                    .iter()
                    .find(|d| d.default)
                    .map(|d| format!("{}  {}", d.form.glyph(), d.label()))
                    .unwrap_or_default();
                let text = format!("Applies to every output  ·  now playing on {out}");
                ui.add(egui::Label::new(RichText::new(&text).color(DIM).size(12.5)).truncate())
                    .on_hover_text(text);
                return;
            }
            if let Target::Device(id) = &self.target
                && self.st.owns_chain(&self.target)
                && ui
                    .button("Follow Default")
                    .on_hover_text("Use the shared sound again. Saved setups stay in the sidebar.")
                    .clicked()
            {
                self.st.follow_default(id);
                self.sel_band = None;
            }
            egui::ScrollArea::horizontal()
                .id_salt("targets")
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if chip(ui, self.target == Target::Global, self.accent, "Default", None)
                            .on_hover_text("The sound for every device that doesn't have its own")
                            .clicked()
                        {
                            self.target = Target::Global;
                            self.sel_band = None;
                        }
                        let shown: Vec<_> = self
                            .devices
                            .iter()
                            .filter(|d| {
                                d.active || self.st.owns_chain(&Target::Device(d.id.clone())) || self.target == Target::Device(d.id.clone())
                            })
                            .cloned()
                            .collect();
                        for d in &shown {
                            let t = Target::Device(d.id.clone());
                            let own = self.st.owns_chain(&t);
                            let dot = if !d.apo {
                                WARN
                            } else if own {
                                self.accent
                            } else {
                                DIM
                            };
                            let label = format!("{}{}", if d.default { "▸ " } else { "" }, d.short());
                            let mut tip = format!("{}\n{}", d.label(), if own { "Own sound" } else { "Follows Default" });
                            if !d.apo {
                                tip += "\nEqualizer APO not installed on this device";
                            }
                            if !d.active {
                                tip += "\nUnplugged";
                            }
                            let r = chip(ui, self.target == t, self.accent, &label, Some(dot)).on_hover_text(tip);
                            if r.clicked() {
                                self.target = t.clone();
                                self.sel_band = None;
                            }
                            r.context_menu(|ui| {
                                if own {
                                    if ui.button("Follow Default again").clicked() {
                                        self.st.follow_default(&d.id);
                                        ui.close();
                                    }
                                } else if ui.button("Give it its own sound").clicked() {
                                    self.st.detach_device(&d.id, &d.label());
                                    self.target = t.clone();
                                    ui.close();
                                }
                            });
                        }
                        let others: Vec<_> = self
                            .devices
                            .iter()
                            .filter(|d| !shown.iter().any(|s| s.id == d.id))
                            .cloned()
                            .collect();
                        if !others.is_empty() {
                            egui::ComboBox::from_id_salt("more-devices")
                                .selected_text(RichText::new(format!("+{} unplugged", others.len())).color(DIM))
                                .width(130.0)
                                .show_ui(ui, |ui| {
                                    for d in others {
                                        if ui.selectable_label(false, d.label()).clicked() {
                                            self.target = Target::Device(d.id.clone());
                                        }
                                    }
                                });
                        }
                    });
                });
        });
    }

    fn banners(&mut self, ui: &mut Ui) {
        let mut list = Vec::new();
        let mic = self.target.is_mic();
        match &self.update {
            super::UpdateState::Available(r) if !self.update_snoozed => list.push(Banner::Update(r.clone())),
            _ => {}
        }
        let focus_dev = match &self.target {
            Target::Device(id) | Target::Mic(id) => self.device(id).cloned(),
            Target::Global => self.devices.iter().find(|d| d.default).cloned(),
        };
        let missing_on = focus_dev.as_ref().filter(|d| !d.apo && d.active).map(|d| (d.id.clone(), d.label()));
        match (&self.apo, self.hooked, missing_on) {
            (None, _, _) => list.push(Banner::GetApo),
            // Easy Effects needs no per-device setup; the preset is written on the first change.
            _ if !cfg!(windows) => {}
            (Some(_), false, Some((id, dev))) => list.push(Banner::Setup(id, dev)),
            (Some(_), false, None) => list.push(Banner::Hook),
            (Some(_), true, Some((id, dev))) => list.push(Banner::InstallOn(id, dev)),
            _ => {}
        }
        if let Some(d) = focus_dev.as_ref().filter(|d| cfg!(windows) && mic && self.enh_blocked.contains(&d.id)) {
            list.push(Banner::Enhancement(d.id.clone(), d.label()));
        }
        if mic && self.apo.is_some() && self.pack == equinox::effectpack::Status::Missing && !self.pack_snoozed {
            list.push(Banner::Pack);
        }
        if !mic && let Some((id, _)) = &self.aeq.offer {
            if self.st.active_setup == Some(*id)
                || self.st.devices.iter().any(|d| d.active_setup == Some(*id))
                || (self.st.mode == Mode::Auto && self.st.auto_outputs.iter().any(|d| d.setup == Some(*id)))
                || self.st.setup(*id).is_none()
            {
                self.aeq.offer = None;
            } else {
                list.push(Banner::Download(*id));
            }
        }
        // Active rules that touch what's shown (rules only ever act on outputs).
        for r in self.st.rules.iter().rev().filter(|r| !mic && self.active_rules.contains(&r.id)) {
            let touches = match &r.action {
                Action::UseSetup { target, .. } | Action::UseProfile { target, .. } | Action::Strength { target, .. } => {
                    (self.st.mode == Mode::Auto && *target == Target::Global) || self.st.owner(target) == self.st.owner(&self.target)
                }
                Action::Bypass { .. } => self.bypass_rule() == Some(r.id),
            };
            if touches {
                list.push(Banner::Rule(r.id));
            }
        }
        if cfg!(windows)
            && let Target::Device(id) = &self.target
            && !self.st.owns_chain(&self.target)
        {
            list.push(Banner::Following(id.clone()));
        }
        if let Some(d) = focus_dev.as_ref().filter(|_| mic) {
            if let Some(m) = self.mlib.suggestions.get(&d.id) {
                let has = self.st.chain(&self.target).correction.is_some();
                let dismissed = self.st.mic(&d.id).and_then(|x| x.dismissed_suggestion.clone()) == Some(m.key());
                if !has && !dismissed {
                    list.push(Banner::SuggestMic(d.id.clone(), m.clone()));
                }
            }
        } else if let Some(d) = &focus_dev
            && let Some(e) = self.aeq.suggestions.get(&d.id)
        {
            let t = Target::Device(d.id.clone());
            let has = self.st.chain(&t).correction.is_some();
            let dismissed = self.st.device(&d.id).and_then(|x| x.dismissed_suggestion.clone()) == Some(e.key());
            if !has && !dismissed {
                list.push(Banner::Suggest(d.id.clone(), e.clone()));
            }
        }

        // Put actionable audio failures first. Keep extra notices available
        // without pushing the graph out of the window.
        list.sort_by_key(|banner| match banner {
            Banner::Rule(_) => 1,
            Banner::Following(_) => 2,
            Banner::Suggest(..) | Banner::SuggestMic(..) => 3,
            Banner::Update(_) => 4,
            _ => 0,
        });
        let extra = list.len().saturating_sub(1);
        if extra > 0 && !self.show_notices {
            list.truncate(1);
        }
        egui::ScrollArea::vertical().id_salt("eq-notices").max_height(122.0).auto_shrink([false,true]).show(ui,|ui| {
        for b in list {
            match b {
                Banner::GetApo if !cfg!(windows) => {
                    banner(
                        ui,
                        BAD,
                        "equinox needs Easy Effects to process system audio. Install it from Flathub (com.github.wwmm.easyeffects) or your package manager.",
                        &[],
                    );
                }
                Banner::GetApo => {
                    let msg = "equinox needs Equalizer APO (free, open source) to process system audio. One click downloads it, installs it and turns the EQ on.";
                    if banner(ui, BAD, msg, &["Install"]) == Some(0) {
                        let ctx = ui.ctx().clone();
                        self.install_everything(&ctx);
                    }
                }
                Banner::Setup(id, dev) => {
                    let msg =
                        format!("equinox isn't active on {dev} yet. One click sets it up (your old Equalizer APO config is backed up).");
                    match banner(ui, WARN, &msg, &["Set up", "Other devices…"]) {
                        Some(0) => {
                            let ctx = ui.ctx().clone();
                            self.start_apo_setup(&ctx, vec![id], vec![]);
                        }
                        Some(_) => self.open_picker(Some(id)),
                        None => {}
                    }
                }
                Banner::Hook => {
                    let using = if self.foreign.is_empty() {
                        String::new()
                    } else {
                        format!(" It's currently using: {}.", self.foreign.join(", "))
                    };
                    let msg = format!(
                        "Equalizer APO isn't loading equinox yet.{using} Your current config is backed up and can be restored in Settings."
                    );
                    if banner(ui, WARN, &msg, &["Use equinox"]) == Some(0) {
                        self.hook_apo();
                    }
                }
                Banner::InstallOn(id, name) => {
                    let msg = if mic {
                        format!("EQ isn't enabled on {name} yet, so it isn't shaping your voice.")
                    } else {
                        format!("EQ isn't enabled on {name} yet, so you won't hear it there.")
                    };
                    match banner(ui, WARN, &msg, &["Enable EQ here", "Choose devices…"]) {
                        Some(0) => {
                            let ctx = ui.ctx().clone();
                            self.start_apo_setup(&ctx, vec![id], vec![]);
                        }
                        Some(_) => self.open_picker(Some(id)),
                        None => {}
                    }
                }
                Banner::Download(id) => {
                    let Some((_,correction))=&self.aeq.offer else {continue};
                    let Some(setup)=self.st.setup(id) else {continue};
                    let msg=format!("{} finished downloading. Replace the correction in “{}” and keep the current setup playing?",correction.name,setup.name);
                    match banner(ui,VIOLET,&msg,&["Apply to saved setup","Dismiss"]){
                        Some(0) => {
                            if let Some((_,c))=self.aeq.offer.take() && let Some(setup)=self.st.setups.iter_mut().find(|s|s.id==id) {
                                setup.chain.correction=Some(c);
                                self.notify("Saved correction to the original setup",false);
                            }
                        }
                        Some(_) => self.aeq.offer=None,
                        None=>{}
                    }
                }
                Banner::Rule(id) => {
                    let Some(r) = self.st.rules.iter().find(|r| r.id == id) else {
                        continue;
                    };
                    let what = match &r.action {
                        Action::UseSetup { setup, .. } => {
                            format!("using setup {}", self.st.setup(*setup).map(|x| x.name.as_str()).unwrap_or("?"))
                        }
                        Action::UseProfile { profile, .. } => {
                            format!("using {}", self.st.profile(*profile).map(|p| p.name.as_str()).unwrap_or("?"))
                        }
                        Action::Bypass { on: true } => "EQ bypassed".into(),
                        Action::Bypass { on: false } => "EQ forced on".into(),
                        Action::Strength { value, .. } => format!("correction at {:.0}%", value * 100.0),
                    };
                    let msg = format!(
                        "⚡ Rule “{}” is active: {what}. Your edits below change the saved setup underneath it.",
                        r.name
                    );
                    if banner(ui, self.accent, &msg, &["Turn off rule"]) == Some(0)
                        && let Some(r) = self.st.rules.iter_mut().find(|r| r.id == id)
                    {
                        r.enabled = false;
                    }
                }
                Banner::Following(id) => {
                    let name = self.target_name(&Target::Device(id.clone()));
                    let msg = format!("{name} follows the Default sound, so changes here edit Default.");
                    if banner(ui, DIM, &msg, &["Give it its own sound"]) == Some(0) {
                        self.st.detach_device(&id, &name);
                    }
                }
                Banner::Suggest(dev, e) => {
                    let name = self.target_name(&Target::Device(dev.clone()));
                    let msg = format!(
                        "🎧 {name} looks like the {}. Apply its measured correction ({}) for a neutral, accurate sound?",
                        e.name,
                        e.source_label()
                    );
                    match banner(ui, VIOLET, &msg, &["Apply", "Not now"]) {
                        Some(0) => {
                            // Headphone correction belongs to that device only.
                            if self.st.mode == Mode::Global {
                                self.notify(
                                    "Switched to per-device mode so the correction only applies to these headphones",
                                    false,
                                );
                            }
                            if self.st.mode!=Mode::Auto {self.st.detach_device(&dev, &name);}
                            let t = Target::Device(dev.clone());
                            self.target = t.clone();
                            let ctx = ui.ctx().clone();
                            self.fetch_correction(&ctx, e, t);
                        }
                        Some(_) => self.st.device_mut(&dev, &name).dismissed_suggestion = Some(e.key()),
                        None => {}
                    }
                }
                Banner::Update(r) => {
                    let msg = format!(
                        "equinox {} is available upstream (you have {}). This fork doesn't self-update; merge the upstream changes and rebuild.",
                        r.version,
                        equinox::update::current_version()
                    );
                    match banner(ui, self.accent, &msg, &["View release", "Later"]) {
                        Some(0) => ui.ctx().open_url(egui::OpenUrl::new_tab(equinox::update::RELEASES_PAGE)),
                        Some(_) => self.update_snoozed = true,
                        None => {}
                    }
                }
                Banner::Enhancement(id, name) => {
                    let pack = equinox::enhance::pack_name(&id, true);
                    let msg = format!(
                        "{pack} is running on {name} instead of the EQ (Windows uses one or the other), so the EQ isn't shaping your voice."
                    );
                    if banner(ui, WARN, &msg, &["Turn it off"]) == Some(0) {
                        let ctx = ui.ctx().clone();
                        self.run_repair(&ctx, vec![(id, name)]);
                    }
                }
                Banner::Pack => {
                    let msg = "\"Equinox\" isn't in Windows Sound settings yet (your microphone > Audio enhancements). Add it so Windows runs only the EQ on your mic, without Voice Clarity or the driver's effects.";
                    match banner(ui, WARN, msg, &["Add it", "Not now"]) {
                        Some(0) => {
                            let ctx = ui.ctx().clone();
                            self.add_pack(&ctx);
                        }
                        Some(_) => self.pack_snoozed = true,
                        None => {}
                    }
                }
                Banner::SuggestMic(dev, m) => {
                    let name = self.target_name(&Target::Mic(dev.clone()));
                    let msg = format!(
                        "🎤 {name} looks like the {}. Apply its correction from the mic library to even out the microphone's own colouring?",
                        m.name
                    );
                    match banner(ui, VIOLET, &msg, &["Apply", "Not now"]) {
                        Some(0) => {
                            self.st.mic_mut(&dev, &name);
                            self.st.chain_mut(&Target::Mic(dev)).correction = Some(m.correction());
                            self.st.mic_bypass = false;
                            self.notify(format!("{} correction applied", m.name), false);
                        }
                        Some(_) => self.st.mic_mut(&dev, &name).dismissed_suggestion = Some(m.key()),
                        None => {}
                    }
                }
            }
            ui.add_space(6.0);
        }
        });
        if extra > 0 {
            let label = if self.show_notices {
                "Show fewer notices".into()
            } else {
                format!("Show {extra} more")
            };
            if flat(ui, RichText::new(label).color(self.accent)).clicked() {
                self.show_notices = !self.show_notices;
            }
        }
    }

    pub fn hook_apo(&mut self) {
        let Some(a) = self.apo.clone() else { return };
        match a.take_control() {
            Ok(()) => {
                self.refresh_apo();
                self.push();
                self.notify("Equalizer APO now runs equinox", false);
            }
            Err(e) => self.notify(format!("couldn't update config.txt: {e}"), true),
        }
    }

    fn controls(&mut self, ui: &mut Ui) {
        let pid = self.st.chain(&self.target).profile.filter(|id| self.st.profile(*id).is_some());
        ui.horizontal(|ui| {
            self.profile_bar(ui, pid);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let mut adv = self.st.settings.advanced;
                if segmented(ui, &mut adv, &[(false, "Simple"), (true, "Advanced")], self.accent) {
                    self.st.settings.advanced = adv;
                }
            });
        });
        ui.add_space(10.0);
        if self.st.settings.advanced {
            egui::ScrollArea::horizontal()
                .id_salt("band-columns")
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.set_min_width(578.0);
                    self.bands_table(ui);
                });
        } else {
            self.simple(ui);
        }
    }

    /// Header row: which setup this is, and which preset its EQ curve started
    /// from. Edits save into the setup by themselves.
    fn profile_bar(&mut self, ui: &mut Ui, pid: Option<u64>) {
        let mic = self.target.is_mic();
        let preset = pid
            .and_then(|id| self.st.profile(id))
            .filter(|p| !p.private)
            .map(|p| p.name.clone());
        let w = ui.available_width();
        if w >= 550.0
            && let Some(s) = self.st.active_setup_for(&self.target).and_then(|id| self.st.setup(id))
        {
            ui.add_sized(
                [w - 472.0, 28.0],
                egui::Label::new(RichText::new(&s.name).size(14.0).family(semibold()).color(WHITE)).truncate(),
            )
            .on_hover_text(&s.name);
        }
        egui::ComboBox::from_id_salt("preset")
            .selected_text(RichText::new(preset.as_deref().unwrap_or("Custom")).size(13.5).color(WHITE))
            .width((w-305.0).clamp(115.0,170.0))
            .truncate()
            .height(420.0)
            .show_ui(ui, |ui| {
                let list: Vec<(u64, String)> = self.st.profiles_for(mic).map(|p| (p.id, p.name.clone())).collect();
                for (id, n) in list {
                    if ui.selectable_label(pid == Some(id), n).clicked() {
                        self.st.chain_mut(&self.target).profile = Some(id);
                        self.sel_band = None;
                    }
                }
            })
            .response
            .on_hover_text("Load a preset as this setup's EQ curve. It replaces the current curve (Ctrl+Z undoes it). Editing afterwards never changes the preset.");
        ui.menu_button("EQ files", |ui| {
            if ui
                .button("Import EQ…")
                .on_hover_text("Load a preset or correction from TXT or CSV")
                .clicked()
            {
                ui.close();
                self.import(false);
            }
            if ui
                .button("Export EQ (.txt)…")
                .on_hover_text("Filters and preamp only. Use setup backup to include balance and your setup name.")
                .clicked()
            {
                ui.close();
                self.export();
            }
        });
    }

    fn simple(&mut self, ui: &mut Ui) {
        let pid = self.st.chain(&self.target).profile.filter(|id| self.st.profile(*id).is_some());
        let mut tone = pid.and_then(|id| self.st.profile(id)).map(|p| p.tone).unwrap_or_default();
        let before = tone;
        let show_chips = ui.available_width() >= 565.0;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if !show_chips {
                ui.add_space(((ui.available_width() - 332.0) / 2.0).max(0.0));
            }
            for i in 0..4 {
                fader(ui, tone.get_mut(i), 12.0, Tone::NAMES[i], Tone::HINTS[i], self.accent)
                    .on_hover_text("Drag, or focus for arrows and scroll · Shift for fine · Home or double-click to reset");
            }
            if !show_chips {
                return;
            }
            ui.add_space(14.0);
            let sep = ui.available_rect_before_wrap();
            ui.painter().line_segment(
                [egui::pos2(sep.left(), sep.top() + 6.0), egui::pos2(sep.left(), sep.top() + 180.0)],
                Stroke::new(1.0, LINE),
            );
            ui.add_space(18.0);
            ui.vertical(|ui| {
                caption(ui, "Presets (EQ curve)");
                ui.add_space(2.0);
                egui::ScrollArea::vertical().id_salt("presets").max_height(190.0).show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                        let mic = self.target.is_mic();
                        let list: Vec<(u64, String)> = self.st.profiles_for(mic).map(|p| (p.id, p.name.clone())).collect();
                        for (id, n) in list {
                            if chip(ui, pid == Some(id), self.accent, &n, None).clicked() {
                                self.st.chain_mut(&self.target).profile = Some(id);
                                self.sel_band = None;
                            }
                        }
                    });
                });
                let missing = self.st.missing_starter_presets();
                if !self.target.is_mic() && missing > 0 {
                    ui.add_space(6.0);
                    if flat(ui, RichText::new(format!("Restore {missing} starter preset{}", if missing == 1 { "" } else { "s" })).size(11.5).color(self.accent))
                        .on_hover_text("Brings back the starter presets you deleted, with their original settings")
                        .clicked()
                    {
                        let added = self.st.restore_starter_presets();
                        self.notify(format!("Restored {}", added.join(", ")), false);
                    }
                }
                if let Some(p) = pid.and_then(|id| self.st.profile(id))
                    && p.bands.iter().any(|b| b.enabled)
                {
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(format!(
                            "+ {} parametric band(s) in Advanced",
                            p.bands.iter().filter(|b| b.enabled).count()
                        ))
                        .size(11.5)
                        .color(DIM),
                    );
                }
            });
        });
        if tone != before {
            let id = self.st.editable_profile(&self.target);
            if let Some(p) = self.st.profile_mut(id) {
                p.tone = tone;
            }
        }
    }

    fn bands_table(&mut self, ui: &mut Ui) {
        let profile = self.st.chain(&self.target).profile.and_then(|id| self.st.profile(id));
        let mut bands = profile.map(|p| p.bands.clone()).unwrap_or_default();
        let tone_on = profile.is_some_and(|p| !p.tone.is_flat());
        let mut remove = None;
        let cols = [34.0, 46.0, 120.0, 104.0, 96.0, 78.0];
        ui.horizontal(|ui| {
            caption(ui, "Parametric bands");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ghost(ui, "+ Add band").clicked() {
                    let f = suggest_free_freq(&bands);
                    bands.push(Band::new(FilterKind::Peak, f, 0.0, 1.41));
                    self.sel_band = Some(bands.len() - 1);
                }
            });
        });
        ui.horizontal(|ui| {
            ui.set_min_height(24.0);
            let origin = ui.cursor().min;
            let gap = ui.spacing().item_spacing.x;
            let mut x = origin.x;
            for (w, h) in cols.iter().zip(["#", "On", "Type", "Frequency", "Gain", "Q"]) {
                ui.painter().text(
                    egui::pos2(x, origin.y + 13.0),
                    egui::Align2::LEFT_CENTER,
                    h.to_uppercase(),
                    egui::FontId::proportional(10.5),
                    DIM,
                );
                x += w + gap;
            }
        });
        ui.add_space(2.0);
        let row_h = 30.0;
        egui::ScrollArea::vertical()
            .id_salt("bands")
            .auto_shrink([false, true])
            .max_height((ui.available_height() - 22.0).clamp(90.0, 380.0))
            .show(ui, |ui| {
                for (i, b) in bands.iter_mut().enumerate() {
                    let sel = self.sel_band == Some(i);
                    let row = ui
                        .available_rect_before_wrap()
                        .with_max_y(ui.available_rect_before_wrap().top() + row_h);
                    if sel {
                        ui.painter().rect_filled(row.expand2(vec2(4.0, 0.0)), 8.0, RAISED);
                    }
                    ui.horizontal(|ui| {
                        ui.set_min_height(row_h);
                        let c = band_color(i);
                        let (r, resp) = ui.allocate_exact_size(vec2(cols[0], 22.0), Sense::click());
                        ui.painter()
                            .circle_filled(r.center() - vec2(6.0, 0.0), 9.0, if b.enabled { c } else { Color32::BLACK });
                        ui.painter().circle_stroke(r.center() - vec2(6.0, 0.0), 9.0, Stroke::new(1.0, c));
                        ui.painter().text(
                            r.center() - vec2(6.0, 0.0),
                            egui::Align2::CENTER_CENTER,
                            format!("{}", i + 1),
                            egui::FontId::new(10.0, semibold()),
                            if b.enabled { Color32::BLACK } else { c },
                        );
                        if resp.clicked() {
                            self.sel_band = Some(i);
                        }
                        ui.allocate_ui_with_layout(vec2(cols[1], 22.0), Layout::left_to_right(Align::Center), |ui| {
                            switch(ui, &mut b.enabled, self.accent, &format!("Band {}", i + 1));
                        });
                        ui.allocate_ui_with_layout(vec2(cols[2], 24.0), Layout::left_to_right(Align::Center), |ui| {
                            egui::ComboBox::from_id_salt(("kind", i))
                                .selected_text(b.kind.label())
                                .width(cols[2] - 10.0)
                                .show_ui(ui, |ui| {
                                    for k in FilterKind::ALL {
                                        ui.selectable_value(&mut b.kind, k, k.label());
                                    }
                                });
                        });
                        let mut focus = false;
                        ui.allocate_ui_with_layout(vec2(cols[3], 24.0), Layout::left_to_right(Align::Center), |ui| {
                            let speed = (b.freq * 0.004).max(0.1);
                            focus |= ui
                                .add_sized(
                                    [cols[3] - 10.0, 24.0],
                                    egui::DragValue::new(&mut b.freq)
                                        .range(10.0..=22000.0)
                                        .speed(speed)
                                        .suffix(" Hz")
                                        .max_decimals(1),
                                )
                                .is_pointer_button_down_on();
                        });
                        ui.allocate_ui_with_layout(vec2(cols[4], 24.0), Layout::left_to_right(Align::Center), |ui| {
                            ui.add_enabled_ui(b.kind.has_gain(), |ui| {
                                focus |= ui
                                    .add_sized(
                                        [cols[4] - 10.0, 24.0],
                                        egui::DragValue::new(&mut b.gain)
                                            .range(-30.0..=30.0)
                                            .speed(0.05)
                                            .suffix(" dB")
                                            .fixed_decimals(1),
                                    )
                                    .is_pointer_button_down_on();
                            });
                        });
                        ui.allocate_ui_with_layout(vec2(cols[5], 24.0), Layout::left_to_right(Align::Center), |ui| {
                            focus |= ui
                                .add_sized(
                                    [cols[5] - 10.0, 24.0],
                                    egui::DragValue::new(&mut b.q).range(0.1..=30.0).speed(0.01).fixed_decimals(2),
                                )
                                .is_pointer_button_down_on();
                        });
                        if focus {
                            self.sel_band = Some(i);
                        }
                        if flat(ui, RichText::new("✕").color(DIM)).on_hover_text("Remove").clicked() {
                            remove = Some(i);
                        }
                    });
                }
                if bands.is_empty() {
                    ui.add_space(18.0);
                    ui.label(RichText::new("No bands yet. Add one, or double-click the graph where you want it.").color(DIM));
                }
            });
        if tone_on {
            ui.label(
                RichText::new("Simple-mode tone sliders are also shaping this profile.")
                    .size(11.5)
                    .color(DIM),
            );
        }
        if let Some(i) = remove {
            bands.remove(i);
            self.sel_band = None;
        }
        if profile.map(|p| p.bands.as_slice()).unwrap_or_default() != bands.as_slice() {
            let pid = self.st.editable_profile(&self.target);
            let p = self.st.profile_mut(pid).unwrap();
            p.bands = bands;
            for b in &mut p.bands {
                b.clamp();
            }
        }
    }

    pub fn delete_selected_band(&mut self) {
        let Some(i) = self.sel_band else { return };
        if self
            .st
            .chain(&self.target)
            .profile
            .and_then(|id| self.st.profile(id))
            .is_some_and(|p| i < p.bands.len())
        {
            let id = self.st.editable_profile(&self.target);
            self.st.profile_mut(id).unwrap().bands.remove(i);
        }
        self.sel_band = None;
    }

    /// Headphone correction (AutoEq) for outputs, microphone correction (the
    /// mic library) for microphones.
    fn correction_card(&mut self, ui: &mut Ui) {
        let mic = self.target.is_mic();
        card().inner_margin(14.0).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 5.0;
            ui.set_width(ui.available_width());
            caption(ui, if mic { "Microphone correction" } else { "Headphone correction" });
            let corr = self.st.chain(&self.target).correction.as_ref().map(|c|(c.name.clone(),c.source.clone()));
            match corr {
                Some((name,source)) => {
                    ui.horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 16.0;
                            if flat(ui, RichText::new("Remove").size(12.0).color(DIM)).clicked() {
                                self.st.chain_mut(&self.target).correction = None;
                            }
                            if flat(ui, RichText::new("Change").size(12.0).color(DIM)).clicked() {
                                self.open_library();
                            }
                            // Whatever room is left is for the name, cut with an ellipsis.
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                ui.add(
                                    egui::Label::new(RichText::new(&name).size(15.0).family(semibold()).color(WHITE))
                                        .truncate(),
                                )
                                .on_hover_text(&name);
                            });
                        });
                    });
                    ui.label(
                        RichText::new(if source.is_empty() { "Imported".to_string() } else {source})
                        .size(11.5)
                        .color(DIM),
                    );
                    let mut s = self.st.chain(&self.target).strength * 100.0;
                    let changed = ui.horizontal(|ui| {
                        ui.allocate_ui_with_layout(vec2(62.0, 26.0), Layout::left_to_right(Align::Center), |ui| {
                            ui.label(RichText::new("Strength").color(TEXT))
                        });
                        hslider(ui, &mut s, 0.0..=150.0, VIOLET, Some(100.0), "Correction strength", |v| format!("{v:.0} %"))
                            .on_hover_text(if mic {
                                "100% = the full correction. Lower keeps some of the microphone's character. Double-click resets."
                            } else {
                                "100% = measured target. Lower keeps some of the headphone's character. Double-click resets."
                            })
                            .changed()
                    });
                    if changed.inner {
                        self.st.chain_mut(&self.target).strength = (s / 100.0).clamp(0.0, 1.5);
                    }
                }
                None => {
                    ui.label(
                        RichText::new(if mic {
                            "Even out your microphone's own colouring, so your voice starts from neutral. Pick your model from the mic library."
                        } else {
                            "Make your headphones sound neutral with lab measurements from AutoEq: about 9,000 models."
                        })
                        .color(DIM)
                        .size(12.5),
                    );
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if primary(ui, self.accent, if mic { "Find my microphone" } else { "Find my headphones" }).clicked() {
                            self.open_library();
                        }
                        if ghost(ui, "Import…")
                            .on_hover_text("Load a correction file (ParametricEQ.txt, GraphicEQ, CSV)")
                            .clicked()
                        {
                            self.import(true);
                        }
                    });
                }
            }
        });
    }

    fn output_card(&mut self, ui: &mut Ui) {
        let cv = self.curves(false);
        let live_cv = self.curves(true);
        let r = &cv.r;
        let mic = self.target.is_mic();
        card().inner_margin(14.0).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 5.0;
            ui.set_width(ui.available_width());
            caption(ui, if mic { "Input" } else { "Output" });
            let mut auto = self.st.chain(&self.target).auto_preamp;
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(if self.live().chain(&self.target) != self.st.chain(&self.target) {
                        "Saved preamp"
                    } else {
                        "Preamp"
                    })
                    .color(TEXT),
                );
                ui.label(RichText::new(fmt_db(r.preamp)).monospace().color(WHITE));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if switch(ui, &mut auto, self.accent, "Automatic preamp")
                        .on_hover_text("Lower the volume just enough that boosts can't clip")
                        .changed()
                    {
                        let ch = self.st.chain_mut(&self.target);
                        ch.auto_preamp = auto;
                        ch.preamp = r.preamp.clamp(PREAMP_MIN, preamp_max(mic));
                    }
                    ui.label(RichText::new("Auto").size(12.0).color(DIM));
                });
            });
            if !auto {
                let mut p = self.st.chain(&self.target).preamp;
                // Both editors and the CLI use the same manual preamp range.
                let top = preamp_max(mic);
                if hslider(ui, &mut p, PREAMP_MIN..=top, self.accent, Some(0.0), "Preamp", fmt_db).changed() {
                    self.st.chain_mut(&self.target).preamp = (p * 10.0).round() / 10.0;
                }
            }
            let live = self.live();
            let r = &live_cv.r;
            let margin = r.clip_margin();
            let (c, t) = if live.bypassed(&self.target) {
                (DIM, "Bypassed".to_string())
            } else if margin > 0.05 {
                (BAD, format!("Can clip by {}: lower the preamp or turn on Auto", fmt_db(margin)))
            } else {
                (GOOD, format!("No clipping  ·  peak boost {}", fmt_db(r.peak.max(0.0))))
            };
            ui.horizontal(|ui| {
                let (rr, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                ui.painter().circle_filled(rr.center(), 3.5, c);
                ui.label(RichText::new(t).size(11.5).color(DIM));
            });
            ui.add_space(2.0);
            if mic && !cfg!(windows) {
                return;
            }
            if mic {
                self.mic_check_row(ui);
                // Microphones are one channel; in place of balance, how loud you hear yourself.
                let mut v = self.st.settings.monitor_volume * 100.0;
                let changed = ui.horizontal(|ui| {
                    ui.allocate_ui_with_layout(vec2(62.0, 26.0), Layout::left_to_right(Align::Center), |ui| {
                        ui.label(RichText::new("Monitor").color(TEXT))
                    });
                    hslider(ui, &mut v, 0.0..=200.0, self.accent, Some(100.0), "Monitor volume", |v| {
                        format!("{v:.0} %")
                    })
                    .on_hover_text("How loud \"Hear yourself\" plays back. It doesn't change what others hear.")
                    .changed()
                });
                if changed.inner {
                    self.st.settings.monitor_volume = (v / 100.0).clamp(0.0, 2.0);
                }
                return;
            }
            let mut bal = self.st.chain(&self.target).balance;
            let changed = ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(vec2(62.0, 26.0), Layout::left_to_right(Align::Center), |ui| {
                    ui.label(RichText::new("Balance").color(TEXT))
                });
                hslider(
                    ui,
                    &mut bal,
                    -BALANCE_LIMIT..=BALANCE_LIMIT,
                    self.accent,
                    Some(0.0),
                    "Balance",
                    |v| {
                        if v.abs() < 0.05 {
                            "center".into()
                        } else if v > 0.0 {
                            format!("R {v:.1}")
                        } else {
                            format!("L {:.1}", -v)
                        }
                    },
                )
                .on_hover_text("Fix a channel imbalance. Double-click to center.")
                .changed()
            });
            if changed.inner {
                self.st.chain_mut(&self.target).balance = (bal * 10.0).round() / 10.0;
            }
        });
    }

    /// "Check it works": measures the microphone and says whether the EQ is in its signal.
    fn mic_check_row(&mut self, ui: &mut Ui) {
        let Target::Mic(id) = self.target.clone() else { return };
        ui.horizontal(|ui| {
            if self.mic_checking.as_deref() == Some(id.as_str()) {
                ui.spinner();
                ui.label(RichText::new("Listening for 3 seconds…").size(11.5).color(DIM));
                return;
            }
            let verdict = self.mic_verdict.as_ref().filter(|v| v.mic == id).map(|v| v.result.clone());
            let (dot, text) = match &verdict {
                Some(Ok(Some(true))) => (GOOD, "Measured: the EQ is in your microphone's signal".to_string()),
                Some(Ok(Some(false))) => (BAD, "Measured: the EQ is not reaching this microphone".to_string()),
                Some(Ok(None)) => (DIM, "The EQ is too close to flat to measure".to_string()),
                Some(Err(e)) => (WARN, e.clone()),
                None => (DIM, String::new()),
            };
            if verdict.is_some() {
                let (r, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 3.5, dot);
                ui.add(egui::Label::new(RichText::new(text).size(11.5).color(DIM)).wrap());
            }
            let label = if verdict.is_some() {
                "Check again"
            } else {
                "Check that the EQ reaches the microphone"
            };
            if flat(ui, RichText::new(label).size(11.5).color(self.accent))
                .on_hover_text("Records the microphone raw and processed for 3 seconds and compares them. Nothing is saved.")
                .clicked()
            {
                let ctx = ui.ctx().clone();
                self.check_microphone(&ctx, id.clone());
            }
        });
    }

    /// The browser that fits the target: AutoEq for outputs, the mic library for microphones.
    fn open_library(&mut self) {
        if self.target.is_mic() {
            self.mlib.open = true;
            self.mlib.focus = true;
            return;
        }
        self.aeq.open = true;
        self.aeq.focus = true;
        self.aeq.error = None;
    }

    pub fn miclib_modal(&mut self, ctx: &egui::Context) {
        if !self.mlib.open {
            return;
        }
        let Target::Mic(mic_id) = self.target.clone() else {
            self.mlib.open = false;
            return;
        };
        let modal = egui::Modal::new(egui::Id::unique("miclib"))
            .frame(
                egui::Frame::new()
                    .fill(CARD)
                    .stroke(Stroke::new(1.0, FAINT))
                    .corner_radius(16)
                    .inner_margin(20.0),
            )
            .backdrop_color(Color32::from_black_alpha(190));
        let resp = modal.show(ctx, |ui| {
            ui.set_width(560.0);
            ui.horizontal(|ui| {
                heading(ui, "Find your microphone");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if flat(ui, RichText::new("✕").color(DIM)).clicked() {
                        self.mlib.open = false;
                    }
                });
            });
            ui.label(
                RichText::new(format!("Correction goes on: {}", self.target_name(&self.target)))
                    .size(12.0)
                    .color(DIM),
            );
            ui.add_space(8.0);
            let r = ui.add(
                egui::TextEdit::singleline(&mut self.mlib.query)
                    .hint_text("Model, e.g. SM7B, Yeti, AT2020, QuadCast…")
                    .desired_width(f32::INFINITY)
                    .font(egui::FontId::proportional(15.0))
                    .margin(vec2(12.0, 9.0)),
            );
            if self.mlib.focus {
                r.request_focus();
                self.mlib.focus = false;
            }
            ui.add_space(6.0);
            let lib = self.mlib.lib.clone();
            let q = self.mlib.query.trim().to_string();
            let mut results: Vec<&equinox::miclib::Mic> = equinox::miclib::search(&lib, &q, 400);
            // With no query, the model recognised from this microphone's name leads the list.
            let recognised = self.mlib.suggestions.get(&mic_id).map(|m| m.name.clone()).filter(|_| q.is_empty());
            if let Some(name) = &recognised
                && let Some(i) = results.iter().position(|m| &m.name == name)
            {
                let m = results.remove(i);
                results.insert(0, m);
            }
            caption(
                ui,
                &if q.is_empty() {
                    format!("All {} microphones", results.len())
                } else {
                    format!("{} match{}", results.len(), if results.len() == 1 { "" } else { "es" })
                },
            );
            let row_h = 40.0;
            let mut pick = None;
            egui::ScrollArea::vertical()
                .max_height(360.0)
                .auto_shrink([false, true])
                .show_rows(ui, row_h, results.len(), |ui, range| {
                    for i in range {
                        let m = results[i];
                        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), row_h - 4.0), Sense::click());
                        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, resp.enabled(), &m.name));
                        focus_outline(ui, &resp, self.accent);
                        if resp.hovered() {
                            ui.painter().rect_filled(rect, 8.0, RAISED);
                        }
                        ui.painter().text(
                            rect.left_center() + vec2(12.0, 0.0),
                            egui::Align2::LEFT_CENTER,
                            &m.name,
                            egui::FontId::proportional(14.0),
                            if m.generic { TEXT } else { WHITE },
                        );
                        let lead = i == 0 && (recognised.is_some() || !q.is_empty());
                        let tag = match (lead, recognised.is_some()) {
                            (true, true) => "your microphone · ",
                            (true, false) => "best match · ",
                            _ => "",
                        };
                        ui.painter().text(
                            rect.right_center() - vec2(12.0, 0.0),
                            egui::Align2::RIGHT_CENTER,
                            format!("{tag}{}", m.kind),
                            egui::FontId::proportional(11.5),
                            if lead { self.accent } else { DIM },
                        );
                        let resp = if m.note.is_empty() { resp } else { resp.on_hover_text(&m.note) };
                        if resp.clicked() {
                            pick = Some(m);
                        }
                    }
                });
            if results.is_empty() {
                ui.label(
                    RichText::new("Not in the library yet. Try one of the generic starting points (search \"generic\"), or import a file.")
                        .size(12.0)
                        .color(DIM),
                );
            }
            let first = results.first().copied().filter(|_| !q.is_empty());
            if let Some(m) = correction_pick(&r, pick, first) {
                let name = self.target_name(&self.target);
                self.st.mic_mut(&mic_id, &name);
                self.st.chain_mut(&self.target).correction = Some(m.correction());
                self.st.mic_bypass = false;
                self.mlib.open = false;
                self.notify(format!("{} correction applied", m.name), false);
            }
            ui.add_space(8.0);
            ui.label(
                RichText::new("Unlike headphones, nobody publishes lab measurements for microphones, so these are approximated from each maker's published response chart. Treat them as a starting point and set Strength by ear.")
                    .size(11.0)
                    .color(DIM),
            );
            ui.horizontal(|ui| {
                let state = if self.mlib.checking {
                    "checking for updates…".to_string()
                } else if self.mlib.offline {
                    format!("list from {} (offline)", lib.updated)
                } else {
                    format!("list updated {}", lib.updated)
                };
                ui.label(
                    RichText::new(format!("{} microphones · equinox mic library · {state}", lib.mics.len()))
                        .size(11.0)
                        .color(DIM),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if flat(ui, RichText::new("Refresh").size(11.0).color(DIM)).clicked() && !self.mlib.checking {
                        self.load_miclib(ctx);
                    }
                });
            });
        });
        if resp.should_close() {
            self.mlib.open = false;
        }
    }

    pub fn autoeq_modal(&mut self, ctx: &egui::Context) {
        if !self.aeq.open {
            return;
        }
        let modal = egui::Modal::new(egui::Id::unique("autoeq"))
            .frame(
                egui::Frame::new()
                    .fill(CARD)
                    .stroke(Stroke::new(1.0, FAINT))
                    .corner_radius(16)
                    .inner_margin(20.0),
            )
            .backdrop_color(Color32::from_black_alpha(190));
        let resp = modal.show(ctx, |ui| {
            ui.set_width(560.0);
            ui.horizontal(|ui| {
                heading(ui, "Find your headphones");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if flat(ui, RichText::new("✕").color(DIM)).clicked() {
                        self.aeq.close();
                    }
                });
            });
            ui.label(
                RichText::new(format!("Correction goes on: {}", self.target_name(&self.target)))
                    .size(12.0)
                    .color(DIM),
            );
            ui.add_space(8.0);
            let r = ui.add(
                egui::TextEdit::singleline(&mut self.aeq.query)
                    .hint_text("Model, e.g. HD 600, AirPods Pro, WH-1000XM5…")
                    .desired_width(f32::INFINITY)
                    .font(egui::FontId::proportional(15.0))
                    .margin(vec2(12.0, 9.0)),
            );
            if self.aeq.focus {
                r.request_focus();
                self.aeq.focus = false;
            }
            ui.add_space(6.0);
            let Some(idx) = self.aeq.index.clone() else {
                if let Some(e) = self.aeq.error.clone() {
                    ui.label(RichText::new(format!("Couldn't load the AutoEq list: {e}")).color(BAD));
                    if ghost(ui, "Retry").clicked() {
                        self.aeq.error = None;
                        self.load_index(ctx);
                    }
                } else {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new("Loading the AutoEq database…").color(DIM));
                    });
                }
                return;
            };
            if let Some(name) = &self.aeq.fetching {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new(format!("Downloading {name}…")).color(DIM));
                });
            }
            if let Some(e) = &self.aeq.error {
                ui.label(RichText::new(e).color(BAD).size(12.0));
            }
            let q = self.aeq.query.trim().to_string();
            let results: Vec<&equinox::autoeq::Entry> = if q.is_empty() {
                let mut v: Vec<_> = self.aeq.suggestions.values().collect();
                v.sort_by_key(|e| e.key());
                v.dedup_by_key(|e| e.key());
                v
            } else {
                let key = equinox::autoeq::normalize(&q);
                if self.aeq.search.as_ref().is_none_or(|(last, _)| last != &key) {
                    self.aeq.search = Some((key, equinox::autoeq::search_indices(&idx, &q, 120)));
                }
                self.aeq.search.as_ref().unwrap().1.iter().map(|&i| &idx[i]).collect()
            };
            if q.is_empty() {
                caption(
                    ui,
                    if results.is_empty() {
                        "Start typing to search"
                    } else {
                        "Recognised from your devices"
                    },
                );
            } else {
                caption(
                    ui,
                    &format!("{} match{}", results.len(), if results.len() == 1 { "" } else { "es" }),
                );
            }
            let row_h = 40.0;
            let mut pick = None;
            egui::ScrollArea::vertical()
                .max_height(360.0)
                .auto_shrink([false, true])
                .show_rows(ui, row_h, results.len(), |ui, range| {
                    for i in range {
                        let e = results[i];
                        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), row_h - 4.0), Sense::click());
                        resp.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::Button, resp.enabled(), format!("{} · {}", e.name, e.source_label()))
                        });
                        focus_outline(ui, &resp, self.accent);
                        if resp.hovered() {
                            ui.painter().rect_filled(rect, 8.0, RAISED);
                        }
                        ui.painter().text(
                            rect.left_center() + vec2(12.0, 0.0),
                            egui::Align2::LEFT_CENTER,
                            &e.name,
                            egui::FontId::proportional(14.0),
                            WHITE,
                        );
                        let best = i == 0 && !q.is_empty();
                        ui.painter().text(
                            rect.right_center() - vec2(12.0, 0.0),
                            egui::Align2::RIGHT_CENTER,
                            format!("{}{}", if best { "best match · " } else { "" }, e.source_label()),
                            egui::FontId::proportional(11.5),
                            if best { self.accent } else { DIM },
                        );
                        if resp.clicked() {
                            pick = Some(e);
                        }
                    }
                });
            if let Some(e) = correction_pick(&r, pick, results.first().copied()).cloned()
                && self.aeq.fetching.is_none()
            {
                let t = self.target.clone();
                self.fetch_correction(ctx, e, t);
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let age = equinox::autoeq::index_age().map(|a| a.as_secs() / 86400);
                ui.label(
                    RichText::new(format!(
                        "{} profiles from AutoEq by Jaakko Pasanen · {}",
                        idx.len(),
                        if self.aeq.checking {
                            "checking for updates…".to_string()
                        } else {
                            // Checked at every start; older means the last check couldn't reach the server.
                            match age {
                                Some(0) | None => "checked today".to_string(),
                                Some(1) => "last checked yesterday (offline)".to_string(),
                                Some(d) => format!("last checked {d} days ago (offline)"),
                            }
                        }
                    ))
                    .size(11.0)
                    .color(DIM),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if flat(ui, RichText::new("Refresh").size(11.0).color(DIM)).clicked() && !self.aeq.checking {
                        self.load_index(ctx);
                    }
                });
            });
        });
        if resp.should_close() {
            self.aeq.close();
        }
    }

    fn import(&mut self, as_correction: bool) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("EQ files", &["txt", "csv"])
            .add_filter("All files", &["*"])
            .pick_file()
        else {
            return;
        };
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) => return self.notify(format!("couldn't read file: {e}"), true),
        };
        let parsed = eqtext::parse(&text);
        if parsed.is_empty() {
            return self.notify("No filters or curve found in that file", true);
        }
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Imported")
            .replace(" ParametricEQ", "")
            .replace(" GraphicEQ", "");
        let mic = self.target.is_mic();
        if as_correction || !parsed.graphic.is_empty() {
            self.st.chain_mut(&self.target).correction = Some(Correction {
                name: stem.clone(),
                source: "Imported file".into(),
                filters: parsed.bands,
                graphic: parsed.graphic,
            });
            self.notify(
                format!("Loaded {stem} as {} correction", if mic { "microphone" } else { "headphone" }),
                false,
            );
        } else {
            let id = self.st.new_id();
            let name = self.st.unique_name(&stem);
            let n = parsed.bands.len();
            self.st.profiles.push(Profile {
                id,
                name: name.clone(),
                tone: Tone::default(),
                bands: parsed.bands,
                mic,
                private: false,
            });
            self.st.chain_mut(&self.target).profile = Some(id);
            self.st.settings.advanced = true;
            self.notify(format!("Imported {n} filters as {name}"), false);
        }
        if !parsed.warnings.is_empty() {
            self.notify(
                format!("Imported with {} skipped line(s): {}", parsed.warnings.len(), parsed.warnings[0]),
                true,
            );
        }
    }

    fn export(&mut self) {
        let r = engine::resolve(&self.st, self.st.chain(&self.target));
        let name = self
            .st
            .chain(&self.target)
            .profile
            .and_then(|id| self.st.profile(id))
            .map(|p| p.name.clone())
            .unwrap_or_else(|| "equinox".into());
        let Some(path) = rfd::FileDialog::new()
            .set_file_name(format!("{name} ParametricEQ.txt"))
            .add_filter("Text", &["txt"])
            .save_file()
        else {
            return;
        };
        match std::fs::write(&path, eqtext::export(r.preamp, &r.all(), &r.graphic)) {
            Ok(()) => self.notify(format!("Exported to {}", path.display()), false),
            Err(e) => self.notify(format!("couldn't write: {e}"), true),
        }
    }
}

/// A callout with message and buttons. Returns the index of a clicked button.
fn banner(ui: &mut Ui, color: Color32, text: &str, buttons: &[&str]) -> Option<usize> {
    let mut clicked = None;
    egui::Frame::new()
        .fill(color.gamma_multiply(0.07))
        .stroke(Stroke::new(1.0, color.gamma_multiply(0.35)))
        .corner_radius(10)
        .inner_margin(egui::Margin::symmetric(14, 5))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(6.0, 18.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 3.0, color);
                let btn_w = buttons.iter().map(|b| b.len() as f32 * 7.5 + 34.0).sum::<f32>() + 10.0;
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width() - btn_w, 20.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.add(egui::Label::new(RichText::new(text).size(12.5).color(TEXT)).wrap());
                    },
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    for (i, b) in buttons.iter().enumerate().rev() {
                        let btn = egui::Button::new(RichText::new(*b).size(12.5).color(WHITE))
                            .fill(color.gamma_multiply(0.18))
                            .corner_radius(7)
                            .min_size(vec2(0.0, 24.0));
                        if ui.add(btn).clicked() {
                            clicked = Some(i);
                        }
                    }
                });
            });
        });
    clicked
}

/// Pick a frequency for a new band: the widest log gap between existing bands.
fn suggest_free_freq(bands: &[Band]) -> f32 {
    let mut f: Vec<f32> = bands.iter().map(|b| b.freq.ln()).collect();
    f.push(30f32.ln());
    f.push(16000f32.ln());
    f.sort_by(f32::total_cmp);
    let (mut best, mut gap) = (1000f32.ln(), 0.0);
    for w in f.windows(2) {
        if w[1] - w[0] > gap {
            gap = w[1] - w[0];
            best = (w[0] + w[1]) / 2.0;
        }
    }
    (best.exp() / 10.0).round() * 10.0
}

/// The handle of a draggable divider: invisible until hovered or held, with a
/// resize cursor. `vertical` is a bar you drag left and right.
fn splitter_grip(ui: &Ui, resp: &egui::Response, rect: egui::Rect, vertical: bool, accent: Color32) {
    if resp.hovered() || resp.dragged() {
        ui.ctx().set_cursor_icon(if vertical {
            egui::CursorIcon::ResizeHorizontal
        } else {
            egui::CursorIcon::ResizeVertical
        });
        let col = if resp.dragged() { accent } else { DIM };
        let c = rect.center();
        let (a, b) = if vertical {
            (egui::pos2(c.x, c.y - 18.0), egui::pos2(c.x, c.y + 18.0))
        } else {
            (egui::pos2(c.x - 22.0, c.y), egui::pos2(c.x + 22.0, c.y))
        };
        ui.painter().line_segment([a, b], Stroke::new(3.0, col));
    }
}

#[test]
fn enter_respects_focus_in_both_correction_lists() {
    // Both libraries use a single-line search field and clickable painted rows.
    let press_enter = |focus: usize| {
        let ctx = egui::Context::default();
        let mut query = "studio".to_owned();
        let mut selected = None;
        for submit in [false, true] {
            let mut input = egui::RawInput::default();
            if submit {
                input.events.push(egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Default::default(),
                });
            }
            let mut output = ctx.run_ui(input, |ui| {
                let search = ui.text_edit_singleline(&mut query);
                let (_, first) = ui.allocate_exact_size(vec2(180.0, 36.0), Sense::click());
                let (_, second) = ui.allocate_exact_size(vec2(180.0, 36.0), Sense::click());
                let close = ui.button("Close");
                if !submit {
                    [&search, &first, &second, &close][focus].request_focus();
                }
                let pick = [first, second].iter().position(egui::Response::clicked);
                selected = correction_pick(&search, pick, Some(0));
            });
            output.textures_delta.clear();
        }
        selected
    };
    assert_eq!(press_enter(0), Some(0));
    assert_eq!(press_enter(2), Some(1));
    assert_eq!(press_enter(3), None);
}
