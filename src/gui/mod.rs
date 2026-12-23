//! The equinox window. State lives in `state.json`; this UI edits it, pushes
//! it to Equalizer APO as you drag, and picks up changes made by `eqx` or the
//! tray agent.

mod auto;
mod automation;
mod devices_ui;
mod eq;
mod graph;
mod settings;
mod setups;
#[cfg(test)]
mod tests;
pub mod theme;

use equinox::store::Store;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, RichText, Sense, Stroke, pos2, vec2};
use equinox::analyzer::{Analyzer, Source};
use equinox::apo::{self, Apo};
use equinox::autoeq::{self, Entry};
use equinox::devices::{self, AudioDevice};
use equinox::engine;
use equinox::miclib::{self, Library, Mic};
use equinox::model::{Correction, Mode, State, Target};
use equinox::monitor::Monitor;
use equinox::sys;
use equinox::update::{self, Release};

use theme::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Eq,
    /// The same editor, pointed at a microphone.
    Mic,
    Automation,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AgentRequest {
    Start,
    StartWithWindows,
    ConnectRigol,
}

/// AutoEq browser state. At startup the saved index is shown at once and the
/// current one replaces it as soon as the server answers.
#[derive(Default)]
pub struct AutoEqUi {
    pub open: bool,
    pub query: String,
    pub index: Option<Arc<Vec<Entry>>>,
    pub index_rx: Option<Receiver<Result<Vec<Entry>, String>>>,
    /// Asking the server whether the index changed.
    pub checking: bool,
    pending: Option<PendingCorrection>,
    // Keep an unapplied download only while its original setup is inactive.
    offer: Option<(u64, Correction)>,
    search: Option<(String, Vec<usize>)>,
    pub fetching: Option<String>,
    pub error: Option<String>,
    pub focus: bool,
    /// Device id -> recognised headphone model.
    pub suggestions: HashMap<String, Entry>,
}

struct PendingCorrection {
    target: Target,
    owner: Target,
    setup: Option<u64>,
    previous: Option<Correction>,
    rx: Receiver<Result<Correction, String>>,
}

impl PendingCorrection {
    fn new(st: &State, target: Target, rx: Receiver<Result<Correction, String>>) -> Self {
        Self {
            owner: st.owner(&target),
            setup: st.active_setup_for(&target),
            previous: st.chain(&target).correction.clone(),
            target,
            rx,
        }
    }

    fn current(&self, st: &State) -> bool {
        self.owner == st.owner(&self.target)
            && self.setup == st.active_setup_for(&self.target)
            && self.previous == st.chain(&self.target).correction
    }
}

impl AutoEqUi {
    fn close(&mut self) {
        self.open = false;
        self.pending = None;
        self.fetching = None;
    }
}

/// Status of the upstream release check.
#[derive(Clone, Debug, PartialEq, Default)]
pub enum UpdateState {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available(Release),
    Failed(String),
}

enum UpdateMsg {
    /// The answer, and whether the user asked (so failures are worth showing).
    Checked(Result<Option<Release>, String>, bool),
}

/// Result of "check it works" for one microphone.
#[derive(Clone, Debug)]
pub struct MicVerdict {
    pub mic: String,
    /// `Ok(None)`: the EQ is too close to flat to measure.
    pub result: Result<Option<bool>, String>,
}

/// Microphone library browser. The list is small, so it is always in memory:
/// the saved or built-in copy first, the current one once it has downloaded.
#[derive(Default)]
pub struct MicLibUi {
    pub open: bool,
    pub query: String,
    pub lib: Arc<Library>,
    pub rx: Option<Receiver<Result<Option<Library>, String>>>,
    pub checking: bool,
    /// The last check failed (offline): the list shown may not be the newest.
    pub offline: bool,
    pub focus: bool,
    /// Microphone id -> recognised model.
    pub suggestions: HashMap<String, Mic>,
}

pub struct App {
    pub st: State,
    applied: State,
    committed: State,
    undo: Vec<State>,
    redo: Vec<State>,
    last_change: Instant,
    last_apply: Instant,
    save_due: Option<Instant>,
    store: Store,
    preview: Option<std::fs::File>,
    save_error: Option<String>,
    apply_error: Option<String>,
    load_error: Option<String>,
    config_stamp: engine::ConfigStamp,
    effective: State,
    show_saved: bool,
    live_curve_cache: Option<Arc<graph::Curves>>,
    sidebar_open: bool,
    assignments_open: bool,
    show_notices: bool,
    last_poll: Instant,
    last_devices: Instant,
    pub devices: Vec<AudioDevice>,
    /// Input devices, for the Microphone page.
    pub mics: Vec<AudioDevice>,
    /// The microphone the Microphone page shows.
    pub mic_sel: Option<String>,
    /// Where the Equalizer page was, to come back to from the Microphone page.
    out_target: Target,
    pub mlib: MicLibUi,
    /// "Hear yourself" playback, while it's on.
    pub monitor: Option<Monitor>,
    /// Smoothed microphone level for the meter next to the monitor button.
    pub mic_level: f32,
    pub update: UpdateState,
    update_rx: Option<Receiver<UpdateMsg>>,
    /// The update banner was dismissed for this run.
    pub update_snoozed: bool,
    /// Microphones where a Windows effect pack is running instead of the EQ.
    pub enh_blocked: Vec<String>,
    /// Dragged layout while a splitter is held; saved to the settings on release.
    pub graph_h: f32,
    pub right_w: f32,
    /// Snap the side bar back to its default width on the next frame.
    pub sidebar_reset: bool,
    /// Ones already switched this run, so a setting that won't stick isn't fought over.
    enh_tried: std::collections::HashSet<String>,
    enh_rx: Option<Receiver<(String, Result<bool, String>)>>,
    mic_check_rx: Option<Receiver<MicVerdict>>,
    /// The microphone being measured, while "check it works" listens.
    pub mic_checking: Option<String>,
    pub mic_verdict: Option<MicVerdict>,
    pub apo: Option<Apo>,
    pub hooked: bool,
    pub foreign: Vec<String>,
    /// "Equinox" in Sound settings' Audio enhancements.
    pub pack: equinox::effectpack::Status,
    /// The "add Equinox to Sound settings" banner was dismissed for this run.
    pub pack_snoozed: bool,
    pub rule_ctx: engine::Context,
    pub active_rules: Vec<u64>,
    pub target: Target,
    pub page: Page,
    pub sel_band: Option<usize>,
    pub drag_band: Option<usize>,
    pub ctx_band: Option<usize>,
    pub toast: Option<(String, Instant, bool)>,
    pub aeq: AutoEqUi,
    analyzer: Option<Analyzer>,
    pub spectrum: Vec<f32>,
    spec_time: Instant,
    pub freqs: Vec<f32>,
    /// Setup being renamed in the side bar: (id, text).
    pub setup_rename: Option<(u64, String)>,
    scope_edit: Option<String>,
    scope_control: Option<equinox::scope::Control>,
    scope_paused: bool,
    pub autostart: bool,
    pub agent: bool,
    pub accent: Color32,
    pub confirm_reset: bool,
    pub procs: Vec<String>,
    /// Graph dB range, frozen while dragging.
    pub span: f32,
    pub curve_cache: Option<Arc<graph::Curves>>,
    pub picker: devices_ui::Picker,
}

/// `after_update`: started by the updater while the old window is still
/// closing, so wait for it instead of handing over to it.
pub fn run(page: Option<&str>, after_update: bool) {
    let mut guard = sys::single_instance(sys::APP_MUTEX);
    let waited = Instant::now();
    while guard.is_none() && after_update && waited.elapsed() < Duration::from_secs(15) {
        std::thread::sleep(Duration::from_millis(100));
        guard = sys::single_instance(sys::APP_MUTEX);
    }
    let Some(_guard) = guard else {
        sys::focus_app_window();
        return;
    };
    let icon = egui::IconData {
        rgba: equinox::icon::icon_rgba(64),
        width: 64,
        height: 64,
    };
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(sys::WINDOW_TITLE)
            // Matches equinox.desktop, so the launcher, taskbar and window share one icon.
            .with_app_id("equinox")
            .with_icon(icon)
            .with_inner_size([1240.0, 820.0])
            .with_min_inner_size([980.0, 680.0])
            .with_decorations(false)
            .with_transparent(false),
        ..Default::default()
    };
    let open_devices = page == Some("devices");
    let page = match page {
        Some("mic" | "microphone") => Page::Mic,
        Some("automation") => Page::Automation,
        Some("settings") => Page::Settings,
        _ => Page::Eq,
    };
    let _ = eframe::run_native(
        sys::WINDOW_TITLE,
        opts,
        Box::new(move |cc| {
            let mut app = App::new(&cc.egui_ctx);
            app.page = page;
            if open_devices {
                app.open_picker(None);
            }
            Ok(Box::new(app))
        }),
    );
}

impl App {
    fn from_store(ctx: &egui::Context, store: Store, devices: Vec<AudioDevice>) -> App {
        let st = store.saved().clone();
        let accent = Color32::from_rgb(st.settings.accent[0], st.settings.accent[1], st.settings.accent[2]);
        theme::install(ctx);
        theme::style(ctx, accent);
        let target = devices::output_target(st.mode, &devices);
        App {
            mics: vec![],
            mic_sel: None,
            out_target: target.clone(),
            mlib: MicLibUi {
                lib: Arc::new(miclib::bundled()),
                ..Default::default()
            },
            monitor: None,
            mic_level: 0.0,
            update: UpdateState::Idle,
            update_rx: None,
            update_snoozed: false,
            enh_blocked: Vec::new(),
            sidebar_reset: false,
            graph_h: st.settings.graph_h,
            right_w: st.settings.right_w,
            enh_tried: Default::default(),
            enh_rx: None,
            mic_check_rx: None,
            mic_checking: None,
            mic_verdict: None,
            applied: st.clone(),
            committed: st.clone(),
            undo: Vec::new(),
            redo: Vec::new(),
            last_change: Instant::now(),
            last_apply: Instant::now(),
            save_due: None,
            store,
            preview: None,
            save_error: None,
            apply_error: None,
            load_error: None,
            config_stamp: None,
            effective: st.clone(),
            show_saved: false,
            live_curve_cache: None,
            sidebar_open: true,
            assignments_open: false,
            show_notices: false,
            last_poll: Instant::now(),
            last_devices: Instant::now(),
            rule_ctx: engine::Context::default(),
            active_rules: Vec::new(),
            devices,
            apo: None,
            hooked: false,
            foreign: Vec::new(),
            pack: equinox::effectpack::Status::Missing,
            pack_snoozed: false,
            target,
            page: Page::Eq,
            sel_band: None,
            drag_band: None,
            ctx_band: None,
            toast: None,
            aeq: AutoEqUi::default(),
            analyzer: None,
            spectrum: Vec::new(),
            spec_time: Instant::now(),
            freqs: equinox::dsp::log_freqs(360, equinox::dsp::F_MIN, equinox::dsp::F_MAX),
            setup_rename: None,
            scope_edit: None,
            scope_control: None,
            scope_paused: false,
            autostart: false,
            agent: false,
            accent,
            confirm_reset: false,
            procs: Vec::new(),
            span: 12.0,
            curve_cache: None,
            picker: Default::default(),
            st,
        }
    }

    fn new(ctx: &egui::Context) -> App {
        let mut store = Store::default();
        let error = store.reload().err();
        let mut app = App::from_store(ctx, store, devices::list());
        if let Some(error) = error {
            app.load_error = Some(error.to_string());
            return app;
        }
        let first_run = !app.st.settings.setup_done;
        app.rule_ctx = engine::Context::capture(&app.st, &app.devices);
        app.autostart = sys::autostart_enabled();
        app.agent = sys::agent_running();
        app.refresh_scope_pause();
        app.mics = devices::list_capture();
        app.mlib.lib = Arc::new(miclib::cached());
        app.refresh_apo();
        devices::link_new_outputs(&mut app.st, &app.devices);
        devices::link_new_inputs(&mut app.st, &app.mics);
        app.push();
        // Both libraries are re-checked on every start.
        app.load_index(ctx);
        app.load_miclib(ctx);
        app.compute_suggestions();
        if first_run && std::env::var_os("EQUINOX_HOME").is_none() {
            // Starting with Windows is the default there; on Linux it is opt-in.
            if cfg!(windows) {
                match sys::set_autostart(true) {
                    Ok(()) => {
                        app.autostart = true;
                        app.notify("equinox will start with Windows (change in Settings)", false);
                    }
                    Err(e) => app.notify(format!("couldn't set up autostart: {e}"), true),
                }
            }
            app.st.settings.setup_done = true;
            app.applied = app.st.clone();
            app.committed = app.st.clone();
            app.save_changes();
        } else if app.autostart && std::env::var_os("EQUINOX_HOME").is_none() {
            // A newer build than the installed copy: update it, so the tray
            // agent that starts with Windows writes the same config as this app.
            if let Err(e) = sys::refresh_install() {
                app.notify(format!("couldn't update the installed copy: {e}"), true);
            }
        }
        if app.st.settings.agent && app.save_error.is_none() {
            app.launch_agent();
        }
        update::cleanup();
        // Not for development builds, nor for test copies unless they rehearse an update.
        let test_copy = std::env::var_os("EQUINOX_HOME").is_some() && std::env::var_os("EQUINOX_VERSION").is_none();
        if app.st.settings.auto_update && !cfg!(debug_assertions) && !test_copy {
            app.check_update(ctx, false);
        }
        app.repair_microphones(ctx);
        app
    }

    /// Ask GitHub whether there is a newer release.
    pub fn check_update(&mut self, ctx: &egui::Context, manual: bool) {
        // Releases are Windows executables; on Linux you rebuild from source.
        if !cfg!(windows) || matches!(self.update, UpdateState::Checking) {
            return;
        }
        self.update = UpdateState::Checking;
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(UpdateMsg::Checked(update::check(), manual));
            ctx.request_repaint();
        });
        self.update_rx = Some(rx);
    }

    fn poll_update(&mut self) {
        while let Some(rx) = &self.update_rx {
            let Ok(msg) = rx.try_recv() else { break };
            match msg {
                UpdateMsg::Checked(r, manual) => {
                    self.update_rx = None;
                    self.update = match r {
                        Ok(Some(rel)) => {
                            self.update_snoozed = false;
                            UpdateState::Available(rel)
                        }
                        Ok(None) => UpdateState::UpToDate,
                        Err(e) if manual => UpdateState::Failed(e),
                        // A failed check at startup (offline) isn't worth a message.
                        Err(_) => UpdateState::Idle,
                    };
                }
            }
        }
    }

    /// Find microphones whose EQ Windows has replaced with one of its own
    /// effects (Voice Clarity) and, unless that is switched off in Settings,
    /// put each back on its own effects once.
    pub fn repair_microphones(&mut self, ctx: &egui::Context) {
        let blocked: Vec<(String, String)> = self
            .mics
            .iter()
            .filter(|d| d.active && d.apo && equinox::enhance::overridden(&d.id, true))
            .map(|d| (d.id.clone(), d.label()))
            .collect();
        self.enh_blocked = blocked.iter().map(|b| b.0.clone()).collect();
        if !self.st.settings.fix_enhancements || self.enh_rx.is_some() {
            return;
        }
        let todo: Vec<(String, String)> = blocked.into_iter().filter(|b| self.enh_tried.insert(b.0.clone())).collect();
        if !todo.is_empty() {
            self.run_repair(ctx, todo);
        }
    }

    /// Switch these microphones (id, name) to their own effects, off the UI thread:
    /// the device is restarted, which takes about a second.
    pub fn run_repair(&mut self, ctx: &egui::Context, mics: Vec<(String, String)>) {
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            for (id, name) in mics {
                let _ = tx.send((name, equinox::enhance::fix(&id, true)));
            }
            ctx.request_repaint();
        });
        self.enh_rx = Some(rx);
    }

    /// Measure whether the EQ reaches `mic` (three seconds of listening).
    pub fn check_microphone(&mut self, ctx: &egui::Context, mic: String) {
        if self.mic_check_rx.is_some() {
            return;
        }
        let (tx, rx) = channel();
        let (ctx, state) = (ctx.clone(), self.st.clone());
        self.mic_checking = Some(mic.clone());
        self.mic_verdict = None;
        std::thread::spawn(move || {
            let result = equinox::miccheck::run_for(&state, &mic, 3.0).map(|c| c.applied());
            let _ = tx.send(MicVerdict { mic, result });
            ctx.request_repaint();
        });
        self.mic_check_rx = Some(rx);
    }

    pub fn refresh_apo(&mut self) {
        self.apo = apo::detect();
        self.hooked = self.apo.as_ref().is_some_and(|a| a.hooked());
        self.foreign = self.apo.as_ref().map(|a| a.foreign_lines()).unwrap_or_default();
        self.pack = equinox::effectpack::status();
    }

    /// Render and write the Equalizer APO config now.
    pub fn push(&mut self) {
        (self.effective, self.active_rules) = engine::effective(&self.st, &self.rule_ctx);
        self.apply_error = match self
            .store
            .publish(|| engine::apply_effective(&self.effective, &self.devices, self.active_rules.clone()))
        {
            Ok(rep) if rep.apo.is_some() => rep.error,
            Ok(_) => None, // installation banner handles a missing APO
            Err(e) => Some(e.to_string()),
        };
        self.config_stamp = engine::config_stamp();
        if self.save_due.is_none() && self.save_error.is_none() && &self.st != self.store.saved() {
            self.save_due = Some(Instant::now() + Duration::from_millis(400));
        }
        self.applied = self.st.clone();
        self.last_apply = Instant::now();
    }

    fn live(&self) -> &State {
        if self.active_rules.is_empty() { &self.st } else { &self.effective }
    }

    fn accept_external(&mut self, ctx: &egui::Context) {
        self.st = self.store.saved().clone();
        self.committed = self.st.clone();
        self.undo.clear();
        self.redo.clear();
        self.sel_band = None;
        self.drag_band = None;
        self.setup_rename = None;
        self.save_due = None;
        self.save_error = None;
        self.preview = None;
        self.set_accent(ctx, self.st.settings.accent);
        self.rule_ctx = engine::Context::capture(&self.st, &self.devices);
        self.push();
    }

    fn refresh_scope_pause(&mut self) {
        // Keep the stop signal alive even if the tray restarts and the settings
        // directory is read-only. The paused marker covers a full app restart.
        if self.scope_control.is_none() {
            self.scope_control = equinox::scope::Control::open().ok();
        }
        self.scope_paused = self.scope_control.as_ref().is_some_and(|control| control.paused());
    }

    fn launch_agent(&mut self) {
        if let Err(e) = sys::start_agent() {
            self.notify(format!("Couldn't start the tray agent. {e}"), true);
        }
    }

    fn start_agent(&mut self, request: AgentRequest) {
        self.st.settings.agent = true;
        // A newly spawned agent reads state.json on its first tick.
        self.save_settings(request == AgentRequest::ConnectRigol);
        if self.save_error.is_some() {
            self.st.settings.agent = self.store.saved().settings.agent;
            return;
        }
        if request == AgentRequest::StartWithWindows {
            if let Err(e) = sys::set_autostart(true) {
                self.notify(format!("Couldn't enable startup. {e}"), true);
            }
            self.autostart = sys::autostart_enabled();
        }
        self.launch_agent();
    }

    fn save_changes(&mut self) {
        self.save_settings(false);
    }

    fn save_settings(&mut self, connect: bool) {
        self.save_due = None;
        let scope_edit = connect || self.st.settings.scope != self.store.saved().settings.scope;
        let saved = if scope_edit {
            self.refresh_scope_pause();
            let result = self
                .scope_control
                .as_ref()
                .ok_or_else(|| std::io::Error::other("Cannot confirm Rigol stopped. Quit the tray and retry."))
                .and_then(|control| control.change(|paused| self.store.save_scope(&mut self.st, paused, connect)));
            self.refresh_scope_pause();
            if result.is_err() {
                if self.scope_paused {
                    // Retry or an unrelated edit must not re-enable a failed connection.
                    self.st.settings.scope.enabled = false;
                } else {
                    // No acknowledgement from the gate. Don't show a false Off.
                    self.st.settings.scope.clone_from(&self.store.saved().settings.scope);
                }
            }
            self.applied.settings.scope.clone_from(&self.st.settings.scope);
            result
        } else {
            self.store.save(&mut self.st)
        };
        match saved {
            Ok(merged) => {
                self.save_error = None;
                if merged {
                    self.undo.clear();
                    self.redo.clear();
                    self.committed = self.st.clone();
                    self.sel_band = None;
                    self.rule_ctx = engine::Context::capture(&self.st, &self.devices);
                }
                if merged || self.st != self.applied || self.apply_error.is_some() {
                    self.push();
                }
            }
            Err(e) => self.save_error = Some(e.to_string()),
        }
        self.preview = None;
    }

    pub fn notify(&mut self, msg: impl Into<String>, err: bool) {
        self.toast = Some((msg.into(), Instant::now(), err));
    }

    pub fn set_accent(&mut self, ctx: &egui::Context, rgb: [u8; 3]) {
        self.st.settings.accent = rgb;
        self.accent = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
        theme::style(ctx, self.accent);
    }

    /// Show the saved AutoEq index right away, then ask the server for the current one.
    pub fn load_index(&mut self, ctx: &egui::Context) {
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let saved = autoeq::cached_index();
            let had = saved.is_some();
            if let Some(v) = saved {
                let _ = tx.send(Ok(v));
                ctx.request_repaint();
            }
            match autoeq::refresh_index() {
                Ok(Some(v)) => {
                    let _ = tx.send(Ok(v));
                }
                // Unchanged, but the saved copy was unreadable: fetch it whole.
                Ok(None) if !had => {
                    let _ = tx.send(autoeq::load_index(Duration::ZERO).map_err(|e| format!("{e:#}")));
                }
                Ok(None) => {}
                // Offline with a saved index is fine; without one there is nothing to show.
                Err(e) if !had => {
                    let _ = tx.send(Err(format!("{e:#}")));
                }
                Err(_) => {}
            }
            ctx.request_repaint();
        });
        self.aeq.index_rx = Some(rx);
        self.aeq.checking = true;
    }

    /// Ask the repository for a newer microphone library.
    pub fn load_miclib(&mut self, ctx: &egui::Context) {
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(miclib::refresh().map_err(|e| format!("{e:#}")));
            ctx.request_repaint();
        });
        self.mlib.rx = Some(rx);
        self.mlib.checking = true;
    }

    /// Download a correction off-thread and apply it to `target` when it lands.
    pub fn fetch_correction(&mut self, ctx: &egui::Context, entry: Entry, target: Target) {
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        self.aeq.offer = None;
        self.aeq.fetching = Some(entry.name.clone());
        self.aeq.error = None;
        std::thread::spawn(move || {
            let _ = tx.send(autoeq::fetch(&entry).map_err(|e| format!("{e:#}")));
            ctx.request_repaint();
        });
        self.aeq.pending = Some(PendingCorrection::new(&self.st, target, rx));
    }

    fn compute_suggestions(&mut self) {
        self.mlib.suggestions = self
            .mics
            .iter()
            .filter_map(|d| miclib::suggest(&self.mlib.lib, &d.label()).map(|m| (d.id.clone(), m.clone())))
            .collect();
        let Some(idx) = &self.aeq.index else { return };
        self.aeq.suggestions = self
            .devices
            .iter()
            .filter(|d| d.form.is_headphone() || d.form == devices::Form::Other)
            .filter_map(|d| autoeq::suggest(idx, &d.label()).map(|e| (d.id.clone(), e.clone())))
            .collect();
    }

    fn poll_jobs(&mut self) {
        // The index arrives up to twice: the saved copy, then the current one.
        while let Some(rx) = &self.aeq.index_rx {
            match rx.try_recv() {
                Ok(Ok(v)) => {
                    self.aeq.index = Some(Arc::new(v));
                    self.aeq.search = None;
                    self.aeq.error = None;
                    self.compute_suggestions();
                }
                Ok(Err(e)) => self.aeq.error = Some(e),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.aeq.index_rx = None;
                    self.aeq.checking = false;
                }
            }
        }
        while let Some(rx) = &self.enh_rx {
            match rx.try_recv() {
                Ok((name, Ok(true))) => self.notify(
                    format!("Turned off Windows Voice Clarity on {name}: it was running instead of the EQ"),
                    false,
                ),
                Ok((_, Ok(false))) => {}
                Ok((name, Err(e))) => self.notify(format!("{name}: {e}"), true),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.enh_rx = None;
                    // The repair restarted the device; look at everything afresh.
                    self.mics = devices::list_capture();
                    self.enh_blocked.retain(|id| equinox::enhance::overridden(id, true));
                }
            }
        }
        if let Some(rx) = &self.mic_check_rx
            && let Ok(v) = rx.try_recv()
        {
            self.mic_check_rx = None;
            self.mic_checking = None;
            self.mic_verdict = Some(v);
        }
        if let Some(rx) = &self.mlib.rx
            && let Ok(r) = rx.try_recv()
        {
            self.mlib.rx = None;
            self.mlib.checking = false;
            self.mlib.offline = r.is_err();
            if let Ok(Some(lib)) = r {
                self.mlib.lib = Arc::new(lib);
                self.compute_suggestions();
            }
        }
        if let Some(job) = &self.aeq.pending {
            let r = match job.rx.try_recv() {
                Ok(r) => r,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => Err("Download interrupted. Try again.".to_string()),
            };
            let current = job.current(&self.st) && !self.store.changed();
            let target = job.target.clone();
            let original = job.setup;
            self.aeq.pending = None;
            self.aeq.fetching = None;
            match r {
                Ok(c) if !current => {
                    self.aeq.close();
                    if let Some(id) = original
                        && self.st.setup(id).is_some()
                    {
                        self.aeq.offer = Some((id, c));
                    }
                    self.notify("Setup changed. The downloaded correction wasn't applied.", false);
                }
                Ok(c) => {
                    let name = c.name.clone();
                    self.st.chain_mut(&target).correction = Some(c);
                    self.aeq.close();
                    self.notify(format!("{name} correction applied"), false);
                }
                Err(e) => {
                    self.aeq.error = Some(e.clone());
                    self.notify(e, true);
                }
            }
        }
    }

    /// Debounced apply/save, undo checkpoints, external changes, device changes.
    fn tick(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        let pointer_down = ctx.input(|i| i.pointer.any_down());

        // Apply source and pause changes promptly, independently of EQ drag
        // debounce. The tray reads this setting, Equalizer APO doesn't.
        if self.st.settings.scope != self.applied.settings.scope {
            self.save_changes();
        }
        if self.st != self.applied {
            for (links, devices) in [(&mut self.st.auto_outputs, &self.devices), (&mut self.st.auto_inputs, &self.mics)] {
                for link in links.iter_mut().filter(|l| l.name.is_empty()) {
                    if let Some(device) = devices.iter().find(|d| d.id == link.id) {
                        link.name = device.label();
                    }
                }
            }
            self.st.sync_setups();
            self.last_change = now;
            self.save_due = Some(now + Duration::from_millis(400));
            if self.preview.is_none() {
                self.preview = self.store.preview_lock().ok();
            }
            if now.duration_since(self.last_apply) >= Duration::from_millis(45) {
                if self.st.rules != self.applied.rules {
                    self.rule_ctx = engine::Context::capture(&self.st, &self.devices);
                }
                self.push();
            } else {
                ctx.request_repaint_after(Duration::from_millis(50));
            }
        }
        if self.save_due.is_some_and(|due| now >= due) && !pointer_down {
            self.save_changes();
        }
        // Network destinations and microphone sharing are explicit choices.
        // Never undo them as a side effect of restoring a sound.
        self.committed.settings.scope.clone_from(&self.st.settings.scope);
        // One undo step per settled edit (a whole drag is one step).
        if self.st != self.committed && !pointer_down && now.duration_since(self.last_change) > Duration::from_millis(350) {
            self.undo.push(std::mem::replace(&mut self.committed, self.st.clone()));
            if self.undo.len() > 200 {
                self.undo.remove(0);
            }
            self.redo.clear();
        }

        // Changes from eqx / the tray agent.
        if now.duration_since(self.last_poll) > Duration::from_millis(500) {
            self.last_poll = now;
            if self.page == Page::Settings {
                self.refresh_scope_pause();
            }
            if self.store.changed()
                && self.save_due.is_none()
                && self.save_error.is_none()
                && !pointer_down
                && &self.st == self.store.saved()
            {
                match self.store.reload() {
                    Ok(()) => self.accept_external(ctx),
                    Err(e) => self.save_error = Some(e.to_string()),
                }
            }
        }

        // Refresh Auto every second. Finish a drag on its original device.
        let auto = self.st.mode == Mode::Auto || self.st.input_auto;
        let interval = if auto { Duration::from_secs(1) } else { Duration::from_secs(2) };
        if now.duration_since(self.last_devices) >= interval && !(pointer_down && auto) {
            self.last_devices = now;
            let (fresh, fresh_mics) = (devices::list(), devices::list_capture());
            let changed = fresh != self.devices || fresh_mics != self.mics;
            self.devices = fresh;
            self.mics = fresh_mics;
            if changed {
                devices::link_new_outputs(&mut self.st, &self.devices);
                devices::link_new_inputs(&mut self.st, &self.mics);
                self.compute_suggestions();
            }
            self.repair_microphones(ctx);
            // Keep the saved names of set-up microphones current (they label the config).
            for m in &mut self.st.mics {
                if let Some(d) = self.mics.iter().find(|d| d.id == m.id)
                    && m.name != d.label()
                {
                    m.name = d.label();
                }
            }
            self.rule_ctx = engine::Context::capture(&self.st, &self.devices);
            self.refresh_apo();
            self.agent = sys::agent_running();
            if changed
                || self.apply_error.is_some()
                || engine::config_stamp() != self.config_stamp
                || engine::active_rules(&self.st, &self.rule_ctx) != self.active_rules
            {
                self.push();
            }
        }

        if let Some((_, t, _)) = &self.toast
            && t.elapsed() > Duration::from_secs(4)
        {
            self.toast = None;
        }

        self.sync_target();
        // "Hear yourself" follows the Microphone page and the selected microphone.
        let listen_to = match (&self.page, &self.target) {
            (Page::Mic, Target::Mic(id)) => Some(id.clone()),
            _ => None,
        };
        if let Some(m) = &self.monitor {
            match &listen_to {
                Some(id) if m.mic() == id => {
                    m.set_volume(self.st.settings.monitor_volume);
                    let peak = m.take_peak();
                    self.mic_level = if peak > self.mic_level { peak } else { self.mic_level * 0.85 };
                    ctx.request_repaint_after(Duration::from_millis(33));
                }
                Some(id) => self.monitor = Some(Monitor::start(id, self.st.settings.monitor_volume)),
                None => self.monitor = None,
            }
        } else {
            self.mic_level = 0.0;
        }

        // Analyzer runs only while visible and enabled: what's playing on the
        // Equalizer page, the selected microphone on the Microphone page.
        let source = match (&self.page, &self.target) {
            (Page::Eq, _) => Some(Source::Output),
            (Page::Mic, Target::Mic(id)) => Some(Source::Mic(id.clone())),
            _ => None,
        };
        let visible = ctx.input(|i| i.focused || i.viewport().minimized != Some(true));
        let want = source.filter(|_| self.st.settings.analyzer && visible);
        if self.analyzer.as_ref().map(|a| a.source()) != want.as_ref() {
            self.analyzer = want.map(Analyzer::start);
            self.spectrum.clear();
        }
        if let Some(a) = &mut self.analyzer {
            let dt = self.spec_time.elapsed().as_secs_f32().min(0.1);
            self.spec_time = Instant::now();
            let sf = &graph::spectrum_freqs();
            match a.spectrum(sf) {
                Some(s) => {
                    if self.spectrum.len() != s.len() {
                        self.spectrum = vec![-120.0; s.len()];
                    }
                    for (o, n) in self.spectrum.iter_mut().zip(s) {
                        // Fast attack, slow release.
                        *o = if n > *o {
                            *o + (n - *o) * (1.0 - (-dt * 30.0).exp())
                        } else {
                            (*o - dt * 28.0).max(n)
                        };
                    }
                }
                None => {
                    for o in self.spectrum.iter_mut() {
                        *o = (*o - dt * 40.0).max(-120.0);
                    }
                }
            }
            // 30 fps while something is visible; idle polling once it has decayed to silence.
            let silent = self.spectrum.iter().all(|&v| v <= -100.0);
            ctx.request_repaint_after(Duration::from_millis(if silent { 250 } else { 33 }));
        }
        ctx.request_repaint_after(Duration::from_millis(500));
    }

    pub fn undo(&mut self) {
        self.committed.settings.scope.clone_from(&self.st.settings.scope);
        if self.st != self.committed {
            self.undo.push(std::mem::replace(&mut self.committed, self.st.clone()));
        }
        if let Some(mut prev) = self.undo.pop() {
            prev.settings.scope.clone_from(&self.st.settings.scope);
            self.redo.push(std::mem::replace(&mut self.st, prev.clone()));
            self.committed = prev;
            self.sel_band = None;
            self.notify("Undone", false);
        }
    }

    pub fn redo(&mut self) {
        if let Some(mut next) = self.redo.pop() {
            next.settings.scope.clone_from(&self.st.settings.scope);
            self.undo.push(std::mem::replace(&mut self.st, next.clone()));
            self.committed = next;
            self.sel_band = None;
            self.notify("Redone", false);
        }
    }

    /// An output or a microphone by endpoint id.
    pub fn device(&self, id: &str) -> Option<&AudioDevice> {
        self.devices.iter().chain(&self.mics).find(|d| d.id == id)
    }

    /// Outputs, then microphones.
    pub fn all_devices(&self) -> impl Iterator<Item = &AudioDevice> {
        self.devices.iter().chain(&self.mics)
    }

    pub fn target_name(&self, t: &Target) -> String {
        match t {
            Target::Global if self.st.mode == Mode::Global => "All devices".into(),
            Target::Global => "Default".into(),
            Target::Device(id) | Target::Mic(id) => self
                .device(id)
                .map(|d| d.label())
                .or_else(|| {
                    self.st
                        .device(id)
                        .or(self.st.mic(id))
                        .map(|d| d.name.clone())
                        .filter(|n| !n.is_empty())
                })
                .unwrap_or_else(|| "Unknown device".into()),
        }
    }

    /// Point the editor at what the current page is about: the Microphone
    /// page edits the selected microphone, every other page an output.
    fn sync_target(&mut self) {
        if self.page != Page::Mic {
            if self.target.is_mic() {
                self.target = self.out_target.clone();
                self.clear_eq_selection();
                self.monitor = None;
            }
            if self.st.mode == Mode::Auto {
                self.follow_windows();
            } else if self.st.mode == Mode::Global {
                self.target = Target::Global;
            }
            self.out_target = self.target.clone();
            return;
        }
        let current = devices::current_input(&self.mics);
        let selected = if self.st.input_auto {
            current.map(|d| d.id.clone())
        } else {
            let known = self
                .mic_sel
                .as_deref()
                .is_some_and(|id| self.mics.iter().any(|d| d.id == id) || self.st.mic(id).is_some());
            if !known {
                self.mic_sel = current
                    .or_else(|| self.mics.iter().find(|d| d.active))
                    .or_else(|| self.mics.first())
                    .map(|d| d.id.clone())
                    .or_else(|| self.st.mics.first().map(|m| m.id.clone()));
            }
            self.mic_sel.clone()
        };
        if !self.target.is_mic() {
            self.out_target = self.target.clone();
        }
        let next = selected.map(Target::Mic).unwrap_or_else(|| self.out_target.clone());
        if self.target != next {
            self.target = next;
            self.clear_eq_selection();
            self.mlib.open = false;
            self.mic_verdict = None;
            // Monitoring a different microphone requires a fresh click.
            if self.st.input_auto || !self.target.is_mic() {
                self.monitor = None;
            }
        }
    }

    fn title_bar(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let bar = ui
            .available_rect_before_wrap()
            .with_max_y(ui.available_rect_before_wrap().top() + 52.0);
        // Drag area behind everything; buttons placed after take priority.
        let drag = ui.interact(bar, ui.scope_id().with("titlebar"), Sense::click_and_drag());
        if drag.drag_started() {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if drag.double_clicked() {
            let max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!max));
        }
        ui.scope_builder(egui::UiBuilder::new().max_rect(bar.shrink2(vec2(18.0, 0.0))), |ui| {
            ui.horizontal_centered(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
                graph::mini_mark(ui.painter(), r, self.accent);
                ui.label(RichText::new("equinox").size(17.0).family(semibold()).color(WHITE));
                ui.add_space(12.0);
                if matches!(self.page, Page::Eq | Page::Mic) {
                    let label = if self.sidebar_open { "‹ Setups" } else { "› Setups" };
                    if flat(ui, RichText::new(label).color(if self.sidebar_open { self.accent } else { DIM })).clicked() {
                        self.sidebar_open = !self.sidebar_open;
                    }
                }
                for (p, label) in [
                    (Page::Eq, "Output EQ"),
                    (Page::Mic, "Input EQ"),
                    (Page::Automation, "Automation"),
                    (Page::Settings, "Settings"),
                ] {
                    // Automation is Windows-only for now.
                    if !cfg!(windows) && p == Page::Automation {
                        continue;
                    }
                    let sel = self.page == p;
                    let t = RichText::new(label).size(13.5).color(if sel { WHITE } else { DIM });
                    let resp = ui.add(egui::Button::new(if sel { t.family(semibold()) } else { t }).frame(false));
                    if sel {
                        let r = resp.rect;
                        ui.painter().line_segment(
                            [pos2(r.left() + 4.0, r.bottom() + 6.0), pos2(r.right() - 4.0, r.bottom() + 6.0)],
                            Stroke::new(2.0, self.accent),
                        );
                    }
                    if resp.clicked() {
                        self.page = p;
                        self.sync_target();
                    }
                    ui.add_space(6.0);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    for (glyph, action) in [("✕", 0), ("☐", 1), ("—", 2)] {
                        let b = egui::Button::new(RichText::new(glyph).size(13.0).color(DIM))
                            .frame(false)
                            .min_size(vec2(36.0, 30.0));
                        let r = ui.add(b);
                        if r.hovered() && action == 0 {
                            ui.painter()
                                .rect_filled(r.rect, 6.0, Color32::from_rgb(120, 24, 24).gamma_multiply(0.6));
                        }
                        if r.clicked() {
                            match action {
                                0 => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                                1 => {
                                    let max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!max));
                                }
                                _ => ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true)),
                            }
                        }
                    }
                    ui.add_space(14.0);
                    self.power_button(ui);
                });
            });
        });
        ui.advance_cursor_after_rect(bar);
    }

    /// The big on/bypass pill. Bypass is level-matched by default for honest A/B.
    /// On the Microphone page it switches the microphone EQ instead.
    fn power_button(&mut self, ui: &mut egui::Ui) {
        let mic = self.page == Page::Mic;
        let on = !(if mic { self.live().mic_bypass } else { self.live().bypass });
        let forced = !mic && self.bypass_rule().is_some();
        let text = match (mic, on) {
            (_, false) if forced => "RULE · BYPASSED",
            (_, true) if forced => "RULE · EQ ON",
            (false, true) => "OUTPUT EQ ON",
            (true, true) => "INPUT EQ ON",
            (_, false) => "BYPASSED",
        };
        let galley = ui
            .painter()
            .layout_no_wrap(text.into(), egui::FontId::new(12.5, semibold()), Color32::BLACK);
        let size = vec2(galley.size().x + 44.0, 30.0);
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        let t = ui.ctx().animate_bool_responsive(resp.id, on);
        let fill = lerp_color(Color32::from_rgb(24, 24, 27), self.accent, t);
        let p = ui.painter();
        if on {
            p.rect_filled(rect.expand(3.0), 18.0, self.accent.gamma_multiply(0.12));
        }
        p.rect_filled(rect, 15.0, fill);
        p.circle_filled(
            pos2(rect.left() + 16.0, rect.center().y),
            4.0,
            if on { Color32::BLACK } else { DIM },
        );
        p.text(
            pos2(rect.left() + 28.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            text,
            egui::FontId::new(12.5, semibold()),
            if on { Color32::BLACK } else { TEXT },
        );
        focus_outline(ui, &resp, self.accent);
        resp.widget_info(|| egui::WidgetInfo::selected(if forced { egui::Role::Button } else { egui::Role::Switch }, true, on, text));
        let resp = resp.on_hover_text(if forced {
            "Automation controls bypass. Click to review the active rule."
        } else if mic {
            "Bypass the input (microphone) EQ (Ctrl+B). Outputs have their own switch on the Output EQ page."
        } else {
            "Bypass the EQ (Ctrl+B). Level-matched, so the comparison is fair."
        });
        if resp.clicked() {
            self.toggle_bypass();
        }
    }

    fn bypass_rule(&self) -> Option<u64> {
        engine::bypass_override(&self.st, &self.active_rules).map(|(id, _)| id)
    }

    /// Flip the bypass of whatever the current page edits.
    fn toggle_bypass(&mut self) {
        if self.page == Page::Mic {
            self.st.mic_bypass = !self.st.mic_bypass;
        } else if self.bypass_rule().is_some() {
            self.page = Page::Automation;
            self.notify("An active rule controls bypass. Disable it here to take manual control.", false);
        } else {
            self.st.bypass = !self.st.bypass;
        }
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_centered(|ui| {
            ui.add_space(14.0);
            if let Some(message) = self.save_error.clone() {
                ui.label(RichText::new("Save failed").color(BAD));
                if flat(ui, "Retry").clicked() {
                    self.save_changes();
                }
                if flat(ui, "Close without saving").clicked() {
                    self.st = self.store.saved().clone();
                    self.save_due = None;
                    self.preview = None;
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                    return;
                }
                if flat(ui, "Discard edits & reload").clicked() {
                    let ctx = ui.ctx().clone();
                    match self.store.reload() {
                        Ok(()) => self.accept_external(&ctx),
                        Err(e) => self.save_error = Some(e.to_string()),
                    }
                }
                ui.add(egui::Label::new(RichText::new(&message).color(TEXT)).truncate())
                    .on_hover_text(&message);
                return;
            }
            if let Some(message) = self.apply_error.clone() {
                ui.label(RichText::new("EQ apply failed").color(BAD));
                if flat(ui, "Retry").clicked() {
                    self.push();
                }
                ui.add(egui::Label::new(RichText::new(&message).color(TEXT)).truncate())
                    .on_hover_text(&message);
                return;
            }
            let (dot, text) = match (&self.apo, self.hooked) {
                (None, _) if !cfg!(windows) => (BAD, "Easy Effects not found".to_string()),
                (Some(a), hooked) if !cfg!(windows) => (
                    if hooked { GOOD } else { WARN },
                    format!("{} · {}", a.version, if hooked { equinox::easyeffects::current_name() } else { "waiting for the first change".to_string() }),
                ),
                (None, _) => (BAD, "Equalizer APO not installed".to_string()),
                (Some(a), false) => (WARN, format!("Equalizer APO {} · not loading equinox", a.version)),
                (Some(a), true) => {
                    let n = self.all_devices().filter(|d| d.active && d.apo).count();
                    (
                        if n > 0 { GOOD } else { WARN },
                        format!("Equalizer APO {} · {n} device{} active", a.version, if n == 1 { "" } else { "s" }),
                    )
                }
            };
            let (r, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
            ui.painter().circle_filled(r.center(), 3.5, dot);
            ui.label(RichText::new(text).size(11.5).color(DIM));
            ui.label(
                RichText::new(if self.save_due.is_some() { "·  Saving…" } else { "·  Saved" })
                    .size(12.0)
                    .color(DIM),
            );
            if !self.active_rules.is_empty() && self.toast.is_none() {
                let names: Vec<String> = self
                    .st
                    .rules
                    .iter()
                    .filter(|r| self.active_rules.contains(&r.id))
                    .map(|r| r.name.clone())
                    .collect();
                let label = format!("·  ⚡ {}", names.join(", "));
                ui.add(egui::Label::new(RichText::new(&label).size(12.0).color(self.accent)).truncate())
                    .on_hover_text(label);
                return;
            }
            if let Some((msg, _, err)) = &self.toast {
                ui.add_space(12.0);
                ui.add(egui::Label::new(RichText::new(msg).size(12.0).color(if *err { BAD } else { TEXT })).truncate())
                    .on_hover_text(msg);
                return;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(14.0);
                ui.label(RichText::new("Ctrl+Z undo  ·  Ctrl+B bypass  ·  eqx --help").size(12.0).color(DIM));
            });
        });
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let (undo, redo, bypass, del) = ctx.input(|i| {
            let cmd = i.modifiers.command;
            (
                cmd && !i.modifiers.shift && i.key_pressed(egui::Key::Z),
                cmd && (i.key_pressed(egui::Key::Y) || (i.modifiers.shift && i.key_pressed(egui::Key::Z))),
                cmd && i.key_pressed(egui::Key::B),
                i.key_pressed(egui::Key::Delete),
            )
        });
        if undo {
            self.undo();
        }
        if redo {
            self.redo();
        }
        if bypass {
            self.toggle_bypass();
        }
        if del && matches!(self.page, Page::Eq | Page::Mic) {
            self.delete_selected_band();
        }
    }

    /// Edge strips for resizing the borderless window.
    fn resize_edges(&self, ui: &mut egui::Ui) {
        use egui::{CursorIcon as C, ResizeDirection as D};
        let ctx = ui.ctx().clone();
        if ctx.input(|i| i.viewport().maximized.unwrap_or(false)) {
            return;
        }
        let r = ctx.content_rect();
        let e = 5.0;
        let zones = [
            (
                egui::Rect::from_min_max(r.left_top(), pos2(r.left() + e * 2.0, r.top() + e * 2.0)),
                D::NorthWest,
                C::ResizeNorthWest,
            ),
            (
                egui::Rect::from_min_max(pos2(r.right() - e * 2.0, r.top()), pos2(r.right(), r.top() + e * 2.0)),
                D::NorthEast,
                C::ResizeNorthEast,
            ),
            (
                egui::Rect::from_min_max(pos2(r.left(), r.bottom() - e * 2.0), pos2(r.left() + e * 2.0, r.bottom())),
                D::SouthWest,
                C::ResizeSouthWest,
            ),
            (
                egui::Rect::from_min_max(pos2(r.right() - e * 2.0, r.bottom() - e * 2.0), r.right_bottom()),
                D::SouthEast,
                C::ResizeSouthEast,
            ),
            (
                egui::Rect::from_min_max(r.left_top(), pos2(r.left() + e, r.bottom())),
                D::West,
                C::ResizeWest,
            ),
            (
                egui::Rect::from_min_max(pos2(r.right() - e, r.top()), r.right_bottom()),
                D::East,
                C::ResizeEast,
            ),
            (
                egui::Rect::from_min_max(r.left_top(), pos2(r.right(), r.top() + e)),
                D::North,
                C::ResizeNorth,
            ),
            (
                egui::Rect::from_min_max(pos2(r.left(), r.bottom() - e), r.right_bottom()),
                D::South,
                C::ResizeSouth,
            ),
        ];
        for (i, (rect, dir, cursor)) in zones.into_iter().enumerate() {
            let resp = ui.interact(rect, egui::Id::unique(("resize", i)), Sense::drag());
            if resp.hovered() || resp.dragged() {
                ctx.set_cursor_icon(cursor);
            }
            if resp.drag_started() {
                ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(dir));
            }
        }
    }
}

impl App {
    fn layout(&mut self, ui: &mut egui::Ui) {
        let want = if self.st.settings.sidebar_w > 0.0 { self.st.settings.sidebar_w } else { 210.0 };
        // Remember the width once the drag is over.
        if let Some(w) = self.layout_with_sidebar(ui, want)
            && !ui.input(|i| i.pointer.any_down())
            && (w - want).abs() > 0.5
        {
            self.st.settings.sidebar_w = w;
        }
    }

    /// Returns the setups side bar's width when it is showing.
    fn layout_with_sidebar(&mut self, ui: &mut egui::Ui, sidebar_width: f32) -> Option<f32> {
        let ctx = ui.ctx().clone();

        egui::Panel::top("title")
            .exact_size(52.0)
            .frame(egui::Frame::new().fill(BG))
            .show_separator_line(false)
            .show(ui, |ui| self.title_bar(ui));
        egui::Panel::bottom("status")
            .exact_size(30.0)
            .frame(egui::Frame::new().fill(BG).stroke(Stroke::new(1.0, LINE)))
            .show_separator_line(false)
            .show(ui, |ui| self.status_bar(ui));
        let waiting = self.page == Page::Eq && self.st.mode == Mode::Auto && !matches!(self.target, Target::Device(_));
        let mut width = None;
        if self.sidebar_open && !waiting && (self.page == Page::Eq || (self.page == Page::Mic && self.target.is_mic())) {
            let range = if std::mem::take(&mut self.sidebar_reset) { 210.0..=210.0 } else { 150.0..=420.0 };
            let panel = egui::Panel::left("setups")
                .resizable(true)
                .default_size(sidebar_width)
                .size_range(range)
                .frame(egui::Frame::new().fill(BG).stroke(Stroke::new(1.0, LINE)))
                .show_separator_line(false)
                .show(ui, |ui| self.setups_panel(ui));
            width = Some(panel.response.rect.width());
        }
        egui::CentralPanel::no_frame().show(ui, |ui| {
            egui::Frame::new()
                .fill(BG)
                .inner_margin(egui::Margin {
                    left: 18,
                    right: 18,
                    top: 4,
                    bottom: 14,
                })
                .show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    match self.page {
                        Page::Eq | Page::Mic => self.eq_page(ui),
                        Page::Automation => self.automation_page(ui),
                        Page::Settings => self.settings_page(ui),
                    }
                });
        });
        self.autoeq_modal(&ctx);
        self.miclib_modal(&ctx);
        self.picker_modal(&ctx);
        self.assignment_modal(&ctx);
        self.resize_edges(ui);
        ui.painter()
            .rect_stroke(ctx.content_rect(), 0.0, Stroke::new(1.0, LINE), egui::StrokeKind::Inside);
        width
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if let Some(error) = self.load_error.clone() {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.heading("Unable to load your settings");
                ui.label(error);
                ui.label("Your existing file has been preserved. Repair it or restore a backup and retry.");
                if ui.button("Open data folder").clicked() {
                    sys::open_path(&equinox::paths::dir());
                }
                if ui.button("Retry").clicked() {
                    *self = Self::new(&ctx);
                }
                if ui.button("Close").clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
            return;
        }
        self.poll_jobs();
        self.poll_update();
        self.poll_picker();
        self.tick(&ctx);
        self.shortcuts(&ctx);
        // Undo, redo and merged changes can restore a different theme.
        if self.st.settings.accent != [self.accent.r(), self.accent.g(), self.accent.b()] {
            self.set_accent(&ctx, self.st.settings.accent);
        }
        self.layout(ui);
        if ctx.input(|i| i.viewport().close_requested()) && self.st != *self.store.saved() {
            self.save_changes();
            if self.save_error.is_some() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if self.load_error.is_none() && self.st != *self.store.saved() {
            self.save_changes();
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 1.0]
    }
}

/// Lay out `body` in a column of at most `width`, centred horizontally.
pub fn centered(ui: &mut egui::Ui, width: f32, body: impl FnOnce(&mut egui::Ui)) {
    let w = width.min(ui.available_width());
    let pad = ((ui.available_width() - w) / 2.0).max(0.0);
    ui.horizontal_top(|ui| {
        ui.add_space(pad);
        ui.vertical(|ui| {
            ui.set_width(w);
            body(ui);
        });
    });
}
