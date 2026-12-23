//! Background agent (`equinox --tray`): tray icon and menu, global hotkeys,
//! and the loop that re-applies when rules, devices or the state file change.
//! Equalizer APO keeps the EQ running on its own; this only adds automation.

use equinox::store::Store;
use std::time::{Duration, Instant};

use equinox::devices::{self, AudioDevice};
use equinox::engine;
use equinox::model::{Mode, State, Target};
use equinox::scope::{self, Source};
use equinox::sys;
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use windows::Win32::Foundation::WAIT_OBJECT_0;
use windows::Win32::System::Threading::CreateEventW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MSG, MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW, QS_ALLINPUT, TranslateMessage, WM_HOTKEY,
};
use windows::core::HSTRING;

const HK_TOGGLE: i32 = 1;
const HK_NEXT: i32 = 2;
const HK_PREV: i32 = 3;

struct ScopeMenu {
    menu: Submenu,
    enabled: CheckMenuItem,
    output: CheckMenuItem,
    input: CheckMenuItem,
    status: &'static str,
}

impl ScopeMenu {
    fn new() -> Result<Self, Box<dyn std::error::Error>> {
        let menu = Submenu::new("Rigol Audio", true);
        let enabled = CheckMenuItem::new("Send to Rigol", false, false, None);
        let output = CheckMenuItem::new("Output · Windows playback", true, false, None);
        let input = CheckMenuItem::new("Input · Windows default microphone", true, false, None);
        menu.append(&enabled)?;
        menu.append(&PredefinedMenuItem::separator())?;
        menu.append(&output)?;
        menu.append(&input)?;
        Ok(Self {
            menu,
            enabled,
            output,
            input,
            status: "",
        })
    }

    fn select(&self, id: &MenuId, settings: &mut scope::Settings) -> bool {
        if id == self.enabled.id() {
            settings.enabled = self.enabled.is_checked();
        } else if id == self.output.id() {
            settings.source = Source::Output;
        } else if id == self.input.id() {
            settings.source = Source::Input;
        } else {
            return false;
        }
        true
    }

    fn refresh(&mut self, settings: &scope::Settings, status: &'static str) {
        self.status = status;
        self.enabled.set_enabled(settings.address.is_some());
        self.enabled.set_checked(settings.enabled);
        self.output.set_checked(settings.source == Source::Output);
        self.input.set_checked(settings.source == Source::Input);
        self.menu.set_text(format!("Rigol Audio · {} · {status}", settings.source.label()));
    }
}

struct Agent {
    st: State,
    store: Store,
    config_stamp: engine::ConfigStamp,
    active_rules: Vec<u64>,
    retry_apply: bool,
    devices: Vec<AudioDevice>,
    mics: Vec<AudioDevice>,
    tray: TrayIcon,
    open: MenuItem,
    enabled: CheckMenuItem,
    setups: Submenu,
    setup_items: Vec<(MenuId, u64, CheckMenuItem)>,
    setup_sig: Vec<(u64, String)>,
    scope: scope::Sender,
    scope_control: scope::Control,
    scope_menu: ScopeMenu,
    startup: CheckMenuItem,
    quit: MenuItem,
    hotkeys: bool,
    last_tint: [u8; 3],
    ticks: u32,
    /// Microphones whose Windows enhancement was already switched once this
    /// run, so a setting that won't stick isn't fought over.
    repaired: std::collections::HashSet<String>,
}

pub fn run() {
    let Some(_guard) = sys::single_instance(sys::AGENT_MUTEX) else {
        return;
    };
    sys::com_init();
    // Signalled by `sys::stop_agent` (e.g. before updating the installed exe).
    let quit = unsafe { CreateEventW(None, true, false, &HSTRING::from(sys::scoped(sys::AGENT_QUIT_EVENT))) }.ok();
    let Ok(mut agent) = Agent::new() else { return };
    let mut last_tick = Instant::now() - Duration::from_secs(10);
    loop {
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_HOTKEY {
                    agent.hotkey(msg.wParam.0 as i32);
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        while let Ok(e) = TrayIconEvent::receiver().try_recv() {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = e
            {
                sys::open_app();
            }
        }
        while let Ok(e) = MenuEvent::receiver().try_recv() {
            if !agent.menu(e.id) {
                agent.unregister_hotkeys();
                return;
            }
        }
        if last_tick.elapsed() >= Duration::from_millis(1000) || agent.scope_control.needs_reload() {
            last_tick = Instant::now();
            if !agent.tick() {
                agent.unregister_hotkeys();
                return;
            }
        }
        unsafe {
            match quit {
                Some(h) => {
                    if MsgWaitForMultipleObjects(Some(&[h]), false, 100, QS_ALLINPUT) == WAIT_OBJECT_0 {
                        agent.unregister_hotkeys();
                        return;
                    }
                }
                None => {
                    MsgWaitForMultipleObjects(None, false, 100, QS_ALLINPUT);
                }
            }
        }
    }
}

fn icon_tint(state: &State) -> [u8; 3] {
    if state.bypass { [90, 90, 96] } else { state.settings.accent }
}

fn icon(tint: [u8; 3]) -> Icon {
    Icon::from_rgba(equinox::icon::icon_rgba_tinted(32, tint), 32, 32).expect("icon")
}

impl Agent {
    fn new() -> Result<Agent, Box<dyn std::error::Error>> {
        let scope_control = scope::Control::open()?;
        let store = Store::open()?;
        let st = store.saved().clone();
        let menu = Menu::new();
        let open = MenuItem::new("Open equinox", true, None);
        let enabled = CheckMenuItem::new("Equalizer on", true, !st.bypass, None);
        let setups = Submenu::new("Setup", true);
        let startup = CheckMenuItem::new("Start with Windows", true, sys::autostart_enabled(), None);
        let quit = MenuItem::new("Quit tray (EQ stays applied)", true, None);
        menu.append(&open)?;
        menu.append(&PredefinedMenuItem::separator())?;
        menu.append(&enabled)?;
        menu.append(&setups)?;
        menu.append(&PredefinedMenuItem::separator())?;
        let scope_menu = ScopeMenu::new()?;
        menu.append(&scope_menu.menu)?;
        menu.append(&startup)?;
        menu.append(&quit)?;
        let tray = TrayIconBuilder::new()
            .with_icon(icon(icon_tint(&st)))
            .with_tooltip("equinox")
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .build()?;
        let mut a = Agent {
            store,
            config_stamp: None,
            active_rules: Vec::new(),
            retry_apply: true,
            devices: devices::list(),
            mics: if st.input_auto { devices::list_capture() } else { vec![] },
            tray,
            open,
            enabled,
            setups,
            setup_items: Vec::new(),
            setup_sig: Vec::new(),
            scope: Default::default(),
            scope_control,
            scope_menu,
            startup,
            quit,
            hotkeys: false,
            last_tint: icon_tint(&st),
            ticks: 0,
            repaired: Default::default(),
            st,
        };
        a.refresh(true);
        Ok(a)
    }

    /// The chain the tray and hotkeys act on: whatever is playing right now.
    fn target(&self) -> Target {
        devices::output_target(self.st.mode, &self.devices)
    }

    fn save_apply(&mut self) {
        if let Err(e) = self.store.save(&mut self.st) {
            let _ = self.store.reload();
            self.st = self.store.saved().clone();
            self.refresh(true);
            let _ = self.tray.set_tooltip(Some(format!("Equinox save failed · {e}")));
            return;
        }
        self.refresh(true);
    }

    fn refresh(&mut self, changed: bool) {
        if (changed || self.retry_apply)
            && (devices::link_new_outputs(&mut self.st, &self.devices) | devices::link_new_inputs(&mut self.st, &self.mics))
            && let Err(e) = self.store.save(&mut self.st)
        {
            self.st = self.store.saved().clone();
            let _ = self.tray.set_tooltip(Some(format!("Unable to remember device · {e}")));
            self.retry_apply = true;
            return;
        }
        let ctx = engine::Context::capture(&self.st, &self.devices);
        let stamp = engine::config_stamp();
        if !changed && !self.retry_apply && stamp == self.config_stamp && engine::active_rules(&self.st, &ctx) == self.active_rules {
            return;
        }
        let (eff, active) = engine::effective(&self.st, &ctx);
        self.active_rules = active;
        self.retry_apply = true;
        // Don't replace a live drag preview with an older saved curve.
        if let Ok(_preview) = self.store.preview_lock()
            && let Ok(report) = self
                .store
                .publish(|| engine::apply_effective(&eff, &self.devices, self.active_rules.clone()))
        {
            self.retry_apply = report.error.is_some() && stamp.is_some();
            self.config_stamp = engine::config_stamp();
        }
        self.sync_ui(&eff);
    }

    fn pause_scope(&mut self) {
        // Never keep sending from the last good route if we can't verify it.
        self.scope = scope::Sender::default();
        self.scope_menu.refresh(&self.st.settings.scope, "Paused · settings error");
        self.scope_menu.menu.set_enabled(false);
    }

    fn sync_scope(&mut self, changed: bool) {
        if self.scope_control.paused() {
            self.scope = scope::Sender::default();
            let mut off = self.st.settings.scope.clone();
            off.enabled = false;
            self.scope_menu.refresh(&off, "Paused · retry in Settings");
            self.scope_menu.menu.set_enabled(true);
            return;
        }
        if !changed && !self.scope_menu.menu.is_enabled() {
            return; // Stay paused until a successful settings reload.
        }
        let settings = &self.st.settings.scope;
        let status = self.scope.sync(settings);
        if changed || status != self.scope_menu.status {
            self.scope_menu.menu.set_enabled(true);
            self.scope_menu.refresh(settings, status);
        }
    }

    /// Returns false when the agent should exit.
    fn tick(&mut self) -> bool {
        let route_edit = self.scope_control.needs_reload();
        if route_edit && self.scope_control.retire(&mut self.scope).is_err() {
            return true; // Writer holds the send gate. Retry on the next message loop.
        }
        let changed = route_edit || self.store.changed();
        if changed {
            if let Err(e) = self.store.reload() {
                self.pause_scope();
                let _ = self.tray.set_tooltip(Some(format!("Equinox reload failed · {e}")));
                return true;
            }
            self.st = self.store.saved().clone();
        }
        if !self.st.settings.agent {
            return false;
        }
        self.sync_scope(changed);
        let devices = devices::list();
        let mics = if self.st.input_auto { devices::list_capture() } else { vec![] };
        let changed = changed || devices != self.devices || mics != self.mics;
        self.mics = mics;
        self.devices = devices;
        self.refresh(changed);
        self.ticks = self.ticks.wrapping_add(1);
        if self.ticks % 15 == 1 && self.st.settings.fix_enhancements {
            self.repair_microphones();
        }
        true
    }

    /// Windows can put Voice Clarity back on a microphone (after an update, or
    /// for a newly plugged one), which silently replaces the EQ. Switch any
    /// EQ'd microphone back to its own effects.
    fn repair_microphones(&mut self) {
        let fresh;
        let mics = if self.st.input_auto {
            &self.mics
        } else {
            fresh = devices::list_capture();
            &fresh
        };
        for d in mics {
            if d.active && d.apo && equinox::enhance::overridden(&d.id, true) && self.repaired.insert(d.id.clone()) {
                let _ = equinox::enhance::fix(&d.id, true);
            }
        }
    }

    fn sync_ui(&mut self, eff: &State) {
        let t = self.target();
        let ch = eff.chain(&t);
        let label = eff
            .active_setup_for(&t)
            .and_then(|id| eff.setup(id))
            .map(|x| x.name.clone())
            .or_else(|| ch.profile.and_then(|id| eff.profile(id)).map(|p| p.name.clone()))
            .unwrap_or_else(|| "Flat".into());
        let mut tip = if eff.bypass {
            "equinox: bypassed".to_string()
        } else {
            format!("equinox: {label}")
        };
        if self.st.mode == Mode::Auto {
            tip = match devices::current_output(&self.devices) {
                Some(d) => format!("Auto · {} · {}", d.short(), if eff.bypass { "Bypassed" } else { &label }),
                None => "Auto · Waiting for a Windows playback device".into(),
            };
        } else if let Some(c) = &ch.correction {
            tip += &format!(" + {}", c.name);
        }
        if !self.active_rules.is_empty() {
            tip += " ⚡";
        }
        if self.st.input_auto {
            tip += "\nInput · Auto · ";
            if let Some(d) = devices::current_input(&self.mics) {
                tip += &d.short();
                if eff.mic_bypass {
                    tip += " · Bypassed";
                } else if let Some(s) = eff.active_setup_for(&Target::Mic(d.id.clone())).and_then(|id| eff.setup(id)) {
                    tip += &format!(" · {}", s.name);
                }
            } else {
                tip += "Waiting for a microphone";
            }
        }
        let _ = self.tray.set_tooltip(Some(tip));
        let tint = icon_tint(eff);
        if self.last_tint != tint && self.tray.set_icon(Some(icon(tint))).is_ok() {
            self.last_tint = tint;
        }
        self.enabled.set_checked(!eff.bypass);
        let forced = engine::bypass_override(&self.st, &self.active_rules).is_some();
        self.enabled.set_enabled(!forced);
        self.enabled.set_text(if forced {
            "Equalizer on (controlled by automation)"
        } else {
            "Equalizer on"
        });
        self.startup.set_checked(sys::autostart_enabled());

        // Output setups only: the tray and hotkeys act on what's playing.
        let sig: Vec<(u64, String)> = self.st.setups.iter().filter(|x| !x.mic).map(|x| (x.id, x.name.clone())).collect();
        if sig != self.setup_sig {
            for (_, _, item) in self.setup_items.drain(..) {
                let _ = self.setups.remove(&item);
            }
            for (id, name) in &sig {
                let item = CheckMenuItem::new(name, true, false, None);
                let _ = self.setups.append(&item);
                self.setup_items.push((item.id().clone(), *id, item));
            }
            self.setup_sig = sig;
        }
        self.setups
            .set_enabled(self.st.mode != Mode::Auto || matches!(t, Target::Device(_)));
        let current = eff.active_setup_for(&t);
        for (_, id, item) in &self.setup_items {
            item.set_checked(Some(*id) == current);
        }

        if self.st.settings.hotkeys != self.hotkeys {
            if self.st.settings.hotkeys {
                self.register_hotkeys();
            } else {
                self.unregister_hotkeys();
            }
        }
    }

    /// Returns false on Quit.
    fn menu(&mut self, id: MenuId) -> bool {
        if id == *self.open.id() {
            sys::open_app();
        } else if id == *self.enabled.id() {
            self.st.bypass = !self.enabled.is_checked();
            self.save_apply();
        } else if self.scope_menu.select(&id, &mut self.st.settings.scope) {
            let connect = id == *self.scope_menu.enabled.id() && self.st.settings.scope.enabled;
            if let Err(e) = self
                .scope_control
                .change(|paused| self.store.save_scope(&mut self.st, paused, connect))
            {
                self.st = self.store.saved().clone();
                self.pause_scope();
                let _ = self.tray.set_tooltip(Some(format!("Rigol save failed · {e}")));
            }
        } else if id == *self.startup.id() {
            let _ = sys::set_autostart(self.startup.is_checked());
            self.refresh(true);
        } else if id == *self.quit.id() {
            return false;
        } else if let Some((_, sid, _)) = self.setup_items.iter().find(|(mid, _, _)| *mid == id) {
            let (sid, t) = (*sid, self.target());
            if self.st.mode == Mode::Auto {
                let Some(d) = devices::current_output(&self.devices) else {
                    return true;
                };
                self.st.assign_output(&d.id, &d.label(), Some(sid));
            } else {
                self.st.apply_setup(&t, sid);
            }
            self.st.bypass = false;
            self.save_apply();
        }
        true
    }

    fn hotkey(&mut self, id: i32) {
        match id {
            HK_TOGGLE if !self.enabled.is_enabled() => return,
            HK_TOGGLE => self.st.bypass = !self.st.bypass,
            HK_NEXT | HK_PREV => {
                let t = self.target();
                let ids: Vec<u64> = self.st.setups.iter().filter(|x| !x.mic).map(|x| x.id).collect();
                if ids.is_empty() {
                    return;
                }
                let n = ids.len();
                let current = self.st.active_setup_for(&t).and_then(|sid| ids.iter().position(|&s| s == sid));
                let next = match (current, id) {
                    (Some(cur), HK_NEXT) => (cur + 1) % n,
                    (Some(cur), _) => (cur + n - 1) % n,
                    (None, HK_NEXT) => 0,
                    (None, _) => n - 1,
                };
                if self.st.mode == Mode::Auto {
                    let Some(d) = devices::current_output(&self.devices) else {
                        return;
                    };
                    self.st.assign_output(&d.id, &d.label(), Some(ids[next]));
                } else {
                    self.st.apply_setup(&t, ids[next]);
                }
                self.st.bypass = false;
            }
            _ => return,
        }
        self.save_apply();
    }

    fn register_hotkeys(&mut self) {
        let mods = HOT_KEY_MODIFIERS(MOD_CONTROL.0 | MOD_ALT.0 | MOD_NOREPEAT.0);
        unsafe {
            // 'E', VK_OEM_PERIOD, VK_OEM_COMMA. Failure means another app owns the combo.
            let _ = RegisterHotKey(None, HK_TOGGLE, mods, 0x45);
            let _ = RegisterHotKey(None, HK_NEXT, mods, 0xBE);
            let _ = RegisterHotKey(None, HK_PREV, mods, 0xBC);
        }
        self.hotkeys = true;
    }

    fn unregister_hotkeys(&mut self) {
        unsafe {
            for id in [HK_TOGGLE, HK_NEXT, HK_PREV] {
                let _ = UnregisterHotKey(None, id);
            }
        }
        self.hotkeys = false;
    }
}
