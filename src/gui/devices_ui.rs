//! "Where should equinox work?": a Windows 11-style picker of outputs and microphones that installs
//! Equalizer APO on the chosen devices (one UAC prompt) and shows whether it
//! verifiably works, replacing Equalizer APO's Device Selector.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, channel};

use eframe::egui::{self, Align, Color32, Layout, RichText, Sense, Stroke, Ui, pos2, vec2};
use equinox::apo_setup::{self, Report, SetupError};
use equinox::devices::AudioDevice;
use equinox::sys;

use super::App;
use super::theme::*;

#[derive(Default)]
pub struct Picker {
    pub open: bool,
    /// Only explicit edits. Untouched endpoints follow Windows as the list refreshes.
    overrides: HashMap<String, bool>,
    pub show_unplugged: bool,
    pub job: Option<Receiver<Result<Report, SetupError>>>,
    /// Device labels being changed, for the progress view.
    pub busy: Vec<String>,
    requested: Vec<String>,
    pub result: Option<Result<Report, String>>,
}

impl Picker {
    fn open(&mut self, preselect: Option<String>) {
        self.overrides.clear();
        if let Some(id) = preselect {
            self.overrides.insert(id, true);
        }
        self.result = None;
        self.open = true;
    }

    fn desired(&self, device: &AudioDevice) -> bool {
        self.overrides.get(&device.id).copied().unwrap_or(device.apo)
    }

    fn toggle(&mut self, device: &AudioDevice) {
        let next = !self.desired(device);
        if next == device.apo {
            self.overrides.remove(&device.id);
        } else {
            self.overrides.insert(device.id.clone(), next);
        }
    }

    fn changes<'a>(&self, devices: impl Iterator<Item = &'a AudioDevice>) -> (Vec<String>, Vec<String>) {
        let (mut install, mut remove) = (Vec::new(), Vec::new());
        for d in devices {
            match (d.apo, self.desired(d)) {
                (false, true) => install.push(d.id.clone()),
                (true, false) => remove.push(d.id.clone()),
                _ => {}
            }
        }
        (install, remove)
    }
}

impl App {
    pub fn open_picker(&mut self, preselect: Option<String>) {
        self.picker.open(preselect);
    }

    /// Install/remove Equalizer APO on devices in an elevated helper.
    pub fn start_apo_setup(&mut self, ctx: &egui::Context, install: Vec<String>, uninstall: Vec<String>) {
        if self.picker.job.is_some() || (install.is_empty() && uninstall.is_empty()) {
            return;
        }
        self.picker.requested = install.clone();
        self.picker.busy = install
            .iter()
            .chain(&uninstall)
            .map(|id| self.target_name(&equinox::model::Target::Device(id.clone())))
            .collect();
        self.picker.result = None;
        self.picker.open = true;
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(apo_setup::run_elevated(&install, &uninstall, None));
            ctx.request_repaint();
        });
        self.picker.job = Some(rx);
    }

    /// Put "Equinox" in Sound settings' Audio enhancements (or repair it):
    /// installs it, restarts audio so Windows lists it, and selects it on the
    /// microphones that have the EQ. With none, the default microphone gets it.
    pub fn add_pack(&mut self, ctx: &egui::Context) {
        if self.picker.job.is_some() {
            return;
        }
        let mut mics: Vec<&equinox::devices::AudioDevice> = self.mics.iter().filter(|d| d.active && d.apo).collect();
        if mics.is_empty() {
            mics.extend(self.mics.iter().filter(|d| d.active && d.default).take(1));
        }
        let ids: Vec<String> = mics.iter().map(|d| d.id.clone()).collect();
        self.picker.requested = ids.clone();
        self.picker.busy = std::iter::once("\"Equinox\" in Sound settings".to_string())
            .chain(mics.iter().map(|d| d.label()))
            .collect();
        self.picker.result = None;
        self.picker.open = true;
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(apo_setup::run_elevated_pack(&ids));
            ctx.request_repaint();
        });
        self.picker.job = Some(rx);
    }

    /// No Equalizer APO yet: download it, then install it and enable the
    /// default output in one elevated step.
    pub fn install_everything(&mut self, ctx: &egui::Context) {
        if self.picker.job.is_some() {
            return;
        }
        let dev = self
            .devices
            .iter()
            .find(|d| d.default && d.active)
            .map(|d| (d.id.clone(), d.label()));
        self.picker.requested = dev.iter().map(|d| d.0.clone()).collect();
        self.picker.busy = std::iter::once("Equalizer APO (downloading, then installing)".to_string())
            .chain(dev.iter().map(|d| d.1.clone()))
            .collect();
        self.picker.result = None;
        self.picker.open = true;
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let r = apo_setup::download_equalizer_apo().map_err(SetupError::Failed).and_then(|p| {
                let install: Vec<String> = dev.into_iter().map(|d| d.0).collect();
                apo_setup::run_elevated(&install, &[], Some(&p))
            });
            let _ = tx.send(r);
            ctx.request_repaint();
        });
        self.picker.job = Some(rx);
    }

    pub fn poll_picker(&mut self) {
        let Some(rx) = &self.picker.job else { return };
        let r = match rx.try_recv() {
            Ok(result) => result,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(_) => Err(SetupError::Failed(
                "The setup worker stopped unexpectedly. Check device status and retry.".into(),
            )),
        };
        self.picker.job = None;
        self.picker.busy.clear();
        let requested = std::mem::take(&mut self.picker.requested);
        if matches!(&r, Err(SetupError::Cancelled)) {
            self.picker.open = false;
            self.notify("Nothing changed (the admin prompt was cancelled)", false);
            return;
        }
        self.devices = equinox::devices::list();
        self.mics = equinox::devices::list_capture();
        self.refresh_apo();
        if let Ok(rep) = &r {
            if rep.installed_any(&requested) && !self.hooked {
                self.hook_apo();
            } else if self.hooked && rep.error.is_none() {
                self.push();
            }
        }
        self.picker.result = Some(r.map_err(|e| e.to_string()));
    }

    pub fn picker_modal(&mut self, ctx: &egui::Context) {
        if !self.picker.open {
            return;
        }
        let modal = egui::Modal::new(egui::Id::unique("device-picker"))
            .frame(
                egui::Frame::new()
                    .fill(CARD)
                    .stroke(Stroke::new(1.0, FAINT))
                    .corner_radius(16)
                    .inner_margin(22.0),
            )
            .backdrop_color(Color32::from_black_alpha(190));
        let resp = modal.show(ctx, |ui| {
            ui.set_width(600.0);
            if self.picker.job.is_some() {
                self.picker_busy(ui);
            } else if self.picker.result.is_some() {
                self.picker_result(ui);
            } else {
                self.picker_list(ui, ctx);
            }
        });
        if resp.should_close() && self.picker.job.is_none() {
            self.picker.open = false;
        }
    }

    fn picker_list(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        heading(ui, "Where should equinox work?");
        ui.label(
            RichText::new("Turn on the outputs and microphones you want to EQ. You'll get one Windows admin prompt, and sound cuts out for a second while it applies.")
                .size(12.5)
                .color(DIM),
        );
        ui.add_space(12.0);

        // Outputs first, then microphones; unplugged ones only on request.
        let unplugged = self.all_devices().filter(|d| !d.active).count();
        let show_unplugged = self.picker.show_unplugged;
        let shown: Vec<_> = self.all_devices().filter(|d| d.active || show_unplugged).cloned().collect();

        egui::Frame::new()
            .fill(Color32::from_rgb(12, 12, 14))
            .stroke(Stroke::new(1.0, LINE))
            .corner_radius(12)
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(400.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for (i, d) in shown.iter().enumerate() {
                            // A label where the outputs end and the microphones begin.
                            let first_of_kind = i == 0 || shown[i - 1].capture != d.capture;
                            if first_of_kind {
                                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
                                ui.painter().rect_filled(r, 0.0, Color32::from_rgb(16, 16, 18));
                                ui.painter().text(
                                    pos2(r.left() + 16.0, r.center().y),
                                    egui::Align2::LEFT_CENTER,
                                    if d.capture { "MICROPHONES" } else { "OUTPUTS" },
                                    egui::FontId::proportional(10.5),
                                    DIM,
                                );
                            }
                            // Keep focus on the same endpoint across hot-plug and reordering.
                            let (_, rect) = ui.allocate_space(vec2(ui.available_width(), 64.0));
                            let mut resp = ui.interact(rect, ui.scope_id().with(("apo-device", &d.id)), Sense::click());
                            if resp.clicked() {
                                self.picker.toggle(d);
                                resp.mark_changed();
                            }
                            let on = self.picker.desired(d);
                            let p = ui.painter();
                            if resp.hovered() {
                                p.rect_filled(rect, 0.0, Color32::from_rgb(20, 20, 23));
                            }
                            if !first_of_kind {
                                p.line_segment(
                                    [pos2(rect.left() + 16.0, rect.top()), pos2(rect.right() - 16.0, rect.top())],
                                    Stroke::new(1.0, LINE),
                                );
                            }
                            // Device icon tile, lit when EQ is (or will be) on.
                            let tile = egui::Rect::from_center_size(pos2(rect.left() + 34.0, rect.center().y), vec2(36.0, 36.0));
                            p.rect_filled(
                                tile,
                                9.0,
                                if on {
                                    self.accent.gamma_multiply(0.16)
                                } else {
                                    Color32::from_rgb(24, 24, 27)
                                },
                            );
                            p.text(
                                tile.center(),
                                egui::Align2::CENTER_CENTER,
                                d.form.glyph(),
                                egui::FontId::proportional(17.0),
                                if on { self.accent } else { DIM },
                            );
                            let x = rect.left() + 66.0;
                            p.text(
                                pos2(x, rect.top() + 14.0),
                                egui::Align2::LEFT_TOP,
                                &d.name,
                                egui::FontId::new(14.0, semibold()),
                                WHITE,
                            );
                            let mut sub = d.interface.clone();
                            let mut tags = Vec::new();
                            if d.default {
                                tags.push("Default device");
                            }
                            if !d.active {
                                tags.push("Unplugged");
                            }
                            if !tags.is_empty() {
                                sub = format!("{sub}  ·  {}", tags.join("  ·  "));
                            }
                            p.text(
                                pos2(x, rect.top() + 36.0),
                                egui::Align2::LEFT_TOP,
                                sub,
                                egui::FontId::proportional(12.0),
                                DIM,
                            );
                            // Current state on the right.
                            let (label, col) = match (d.apo, on) {
                                (true, true) => ("EQ active", GOOD),
                                (true, false) => ("will be removed", WARN),
                                (false, true) => ("will be enabled", self.accent),
                                (false, false) => ("", DIM),
                            };
                            p.text(
                                pos2(rect.right() - 74.0, rect.center().y),
                                egui::Align2::RIGHT_CENTER,
                                label,
                                egui::FontId::proportional(12.0),
                                col,
                            );
                            let sw = egui::Rect::from_center_size(pos2(rect.right() - 38.0, rect.center().y), vec2(36.0, 20.0));
                            let t = ui.ctx().animate_bool_responsive(resp.id.with("sw"), on);
                            p.rect_filled(sw, 10.0, lerp_color(Color32::from_rgb(38, 38, 42), self.accent, t));
                            p.circle_filled(
                                pos2(egui::lerp(sw.left() + 10.0..=sw.right() - 10.0, t), sw.center().y),
                                7.0,
                                if on { Color32::BLACK } else { Color32::from_gray(170) },
                            );
                            resp.widget_info(|| {
                                let kind = if d.capture { "Input" } else { "Output" };
                                let name = format!("{kind} EQ · {} · {}", d.label(), if label.is_empty() { "Off" } else { label });
                                egui::WidgetInfo::selected(egui::Role::Switch, resp.enabled(), on, name)
                            });
                            focus_outline(ui, &resp, self.accent);
                        }
                        if shown.is_empty() {
                            ui.add_space(20.0);
                            ui.label(RichText::new("No devices found.").color(DIM));
                        }
                    });
            });
        if unplugged > 0 {
            ui.add_space(6.0);
            let t = if self.picker.show_unplugged {
                "Hide unplugged devices".to_string()
            } else {
                format!("Show {unplugged} unplugged device(s)")
            };
            if flat(ui, RichText::new(t).size(12.0).color(DIM)).clicked() {
                self.picker.show_unplugged = !self.picker.show_unplugged;
            }
        }

        let (install, remove) = self.picker.changes(self.all_devices());
        let n = install.len() + remove.len();
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            if flat(ui, RichText::new("Equalizer APO Device Selector").size(12.5).color(DIM))
                .on_hover_text("The original tool, with troubleshooting options")
                .clicked()
                && let Some(a) = &self.apo
                && !sys::run_elevated(&a.device_selector())
            {
                self.notify("couldn't open the Device Selector", true);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let label = match n {
                    0 => "No changes".to_string(),
                    1 => "Apply 1 change".to_string(),
                    n => format!("Apply {n} changes"),
                };
                let apply = ui.add_enabled(
                    n > 0 && self.apo.is_some(),
                    egui::Button::new(RichText::new(label).color(Color32::BLACK).family(semibold()))
                        .fill(self.accent)
                        .corner_radius(8)
                        .min_size(vec2(0.0, 32.0)),
                );
                if apply.clicked() {
                    self.start_apo_setup(ctx, install, remove);
                }
                if ghost(ui, "Cancel").clicked() {
                    self.picker.open = false;
                }
            });
        });
        if self.apo.is_none() {
            ui.label(
                RichText::new("Install Equalizer APO first (Settings has a download link).")
                    .size(12.0)
                    .color(BAD),
            );
        }
    }

    fn picker_busy(&mut self, ui: &mut Ui) {
        heading(ui, "Setting things up…");
        ui.add_space(6.0);
        ui.label(
            RichText::new("Approve the Windows prompt. Sound restarts for a moment, then equinox checks each device really works.")
                .size(12.5)
                .color(DIM),
        );
        ui.add_space(14.0);
        for name in &self.picker.busy {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new(name).color(TEXT));
            });
        }
        ui.add_space(8.0);
    }

    fn picker_result(&mut self, ui: &mut Ui) {
        let result = self.picker.result.clone().unwrap();
        match &result {
            Err(e) => {
                heading(ui, "That didn't work");
                ui.add_space(6.0);
                ui.label(RichText::new(e).color(BAD));
            }
            Ok(rep) => {
                let all_ok = rep.error.is_none()
                    && rep.pack_error.is_none()
                    && rep
                        .devices
                        .iter()
                        .all(|d| d.verified != Some(false) && !d.message.starts_with("couldn't"));
                heading(ui, if all_ok { "All set" } else { "Done, with a few notes" });
                ui.add_space(10.0);
                for d in &rep.devices {
                    let name = self.target_name(&equinox::model::Target::Device(d.guid.clone()));
                    let (glyph, col, text) = if !d.installed && d.message == "removed" {
                        ("−", DIM, "EQ removed".to_string())
                    } else if d.verified == Some(true) {
                        (
                            "✓",
                            GOOD,
                            format!("EQ working{}", d.mode.map(|m| format!("  ·  {}", m.label())).unwrap_or_default()),
                        )
                    } else if d.message.starts_with("couldn't") {
                        ("✕", BAD, d.message.clone())
                    } else {
                        ("!", WARN, d.message.clone())
                    };
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
                        ui.painter().circle_filled(r.center(), 10.0, col.gamma_multiply(0.18));
                        ui.painter().text(
                            r.center(),
                            egui::Align2::CENTER_CENTER,
                            glyph,
                            egui::FontId::new(13.0, semibold()),
                            col,
                        );
                        ui.vertical(|ui| {
                            ui.label(RichText::new(name).color(WHITE));
                            ui.label(RichText::new(text).size(12.0).color(DIM));
                            if !d.note.is_empty() {
                                ui.label(RichText::new(&d.note).size(12.0).color(DIM));
                            }
                        });
                    });
                    ui.add_space(4.0);
                }
                if let Some(e) = &rep.pack_error {
                    ui.label(RichText::new(format!("\"Equinox\" couldn't be added to Sound settings: {e}")).color(BAD));
                } else if rep.pack_ready {
                    ui.label(
                        RichText::new("\"Equinox\" is in Sound settings: Sound > your microphone > Audio enhancements.")
                            .size(12.0)
                            .color(GOOD),
                    );
                }
                if let Some(e) = &rep.error {
                    ui.label(RichText::new(e).color(BAD));
                }
                if rep.reboot_suggested {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("Restart Windows when convenient to make sure everything is picked up.")
                            .size(12.0)
                            .color(WARN),
                    );
                }
            }
        }
        ui.add_space(14.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if primary(ui, self.accent, "Done").clicked() {
                self.picker.open = false;
                self.picker.result = None;
            }
            if ghost(ui, "Back to devices").clicked() {
                self.open_picker(None);
            }
        });
    }
}

#[test]
fn picker_only_changes_explicit_choices_across_device_refreshes() {
    let device = |id: &str, apo: bool| AudioDevice {
        id: id.into(),
        name: "Speakers".into(),
        interface: "USB".into(),
        active: true,
        form: equinox::devices::Form::Speakers,
        apo,
        default: false,
        capture: false,
    };
    let mut picker = Picker::default();
    let mut endpoints = vec![device("new", false), device("old", true), device("untouched", true)];
    picker.open(Some("new".into()));
    picker.toggle(&endpoints[1]);
    // Another program disables one endpoint and a configured device appears.
    endpoints[2].apo = false;
    endpoints.insert(0, device("plugged", true));
    assert_eq!(picker.changes(endpoints.iter()), (vec!["new".into()], vec!["old".into()]));
    // Undo an edit, then let Windows change that endpoint externally.
    picker.toggle(&endpoints[2]);
    endpoints[2].apo = false;
    endpoints[1].apo = true;
    assert_eq!(picker.changes(endpoints.iter()), (vec![], vec![]));
    // A vanished endpoint cannot be submitted, and reopening resets preselection.
    picker.open(Some("missing".into()));
    assert_eq!(picker.changes(endpoints.iter()), (vec![], vec![]));
    picker.open(None);
    endpoints.push(device("missing", false));
    assert_eq!(picker.changes(endpoints.iter()), (vec![], vec![]));
}
