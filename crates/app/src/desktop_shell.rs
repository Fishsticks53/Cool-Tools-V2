//! Desktop integration for the window (stage 7): one running copy, the
//! tray icon and its menu, what closing the window does, starting at
//! sign-in and tray notices. The Windows calls live in
//! `cooltools_platform::desktop`; this module only decides what to do.

use crate::settings::AppSettings;
use crate::{AppWindow, KeyVault, Nav, Settings, Shell};
use cooltools_platform::desktop::{self, Tray, TrayEvent};
use slint::{CloseRequestResponse, ComponentHandle, SharedString};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const TITLE: &str = "Cool Tools";
const ICON: &[u8] = include_bytes!("../assets/cooltools.ico");

const MENU_OPEN: u32 = 1;
const MENU_UPDATE_ALL: u32 = 2;
const MENU_LOCK_VAULT: u32 = 3;
const MENU_OUTPUTS: u32 = 4;
const MENU_QUIT: u32 = 5;

/// What closing the window does (stored in [`AppSettings::close_action`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseAction {
    Ask,
    Tray,
    Quit,
}

impl CloseAction {
    pub fn from_setting(v: u8) -> Self {
        match v {
            1 => Self::Tray,
            2 => Self::Quit,
            _ => Self::Ask,
        }
    }
}

/// What to do when the window's close button is pressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnClose {
    Hide,
    Ask,
    Quit,
}

/// Decides what closing does. Without a tray icon the window can only quit;
/// "Ask" only asks when there is a reason to stay (a SyncPilot schedule),
/// as the UI design says, and quits otherwise.
pub fn on_close(action: CloseAction, has_tray: bool, has_schedule: bool) -> OnClose {
    match (has_tray, action) {
        (false, _) | (true, CloseAction::Quit) => OnClose::Quit,
        (true, CloseAction::Tray) => OnClose::Hide,
        (true, CloseAction::Ask) if has_schedule => OnClose::Ask,
        (true, CloseAction::Ask) => OnClose::Quit,
    }
}

/// Where a click on the last notice leads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeTarget {
    Window,
    SyncPilot,
}

thread_local! {
    static TRAY: RefCell<Option<Tray>> = const { RefCell::new(None) };
    static WINDOW: RefCell<Option<slint::Weak<AppWindow>>> = const { RefCell::new(None) };
    static NOTICE_TARGET: Cell<NoticeTarget> = const { Cell::new(NoticeTarget::Window) };
    static TOLD_ABOUT_TRAY: Cell<bool> = const { Cell::new(false) };
}

fn has_tray() -> bool {
    TRAY.with(|t| t.borrow().is_some())
}

/// Shows a tray notice; does nothing when there is no tray icon.
pub fn notify(title: &str, body: &str, target: NoticeTarget) {
    TRAY.with(|t| {
        if let Some(tray) = t.borrow().as_ref() {
            NOTICE_TARGET.with(|n| n.set(target));
            tray.notify(title, body);
        }
    });
}

/// Brings the window back (from the tray or behind other windows).
pub fn show_window(ui: &AppWindow) {
    if let Err(e) = ui.show() {
        ui.global::<Nav>().set_status(e.to_string().into());
    }
    ui.window().set_minimized(false);
    desktop::focus_own_window(TITLE);
}

fn hide_to_tray(ui: &AppWindow) {
    let _ = ui.hide();
    // Hiding the window is a natural point to lock secrets away.
    ui.global::<KeyVault>().invoke_lock_now();
    if !TOLD_ABOUT_TRAY.with(|t| t.replace(true)) {
        notify(
            "Cool Tools is still running",
            "It's in the notification area. Click the icon to open it, or right-click it to quit.",
            NoticeTarget::Window,
        );
    }
}

fn quit(ui: &AppWindow) {
    ui.global::<KeyVault>().invoke_lock_now();
    TRAY.with(|t| t.borrow_mut().take());
    let _ = slint::quit_event_loop();
}

fn on_ui_thread(f: impl FnOnce(AppWindow) + Send + 'static) {
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(ui) = WINDOW.with(|w| w.borrow().as_ref().and_then(|w| w.upgrade())) {
            f(ui);
        }
    });
}

fn handle_tray(ui: AppWindow, event: TrayEvent) {
    match event {
        TrayEvent::Open | TrayEvent::Menu(MENU_OPEN) => show_window(&ui),
        TrayEvent::NoticeClicked => {
            show_window(&ui);
            if NOTICE_TARGET.with(|n| n.get()) == NoticeTarget::SyncPilot {
                ui.global::<Nav>()
                    .invoke_navigate(crate::syncpilot_vm::PAGE);
                crate::syncpilot_vm::open_notice_target(&ui);
            }
        }
        TrayEvent::Menu(MENU_UPDATE_ALL) => crate::syncpilot_vm::update_all(&ui),
        TrayEvent::Menu(MENU_LOCK_VAULT) => ui.global::<KeyVault>().invoke_lock_now(),
        TrayEvent::Menu(MENU_OUTPUTS) => ui.global::<Settings>().invoke_open_outputs(),
        TrayEvent::Menu(MENU_QUIT) => quit(&ui),
        TrayEvent::Menu(_) => {}
    }
}

/// Claims the single running copy. Returns `false` when another copy is
/// already running (it has been asked to show itself) and this one should
/// exit straight away.
pub fn claim_single_instance() -> bool {
    let instance = desktop::claim_single_instance(|| on_ui_thread(|ui| show_window(&ui)));
    instance == desktop::Instance::Primary
}

/// Adds the tray icon, the close handling and the Window settings.
/// Returns whether the tray icon is there.
pub fn install(ui: &AppWindow, state: Rc<RefCell<AppSettings>>) -> bool {
    WINDOW.with(|w| *w.borrow_mut() = Some(ui.as_weak()));
    let st = ui.global::<Settings>();
    let tray = desktop::start_tray(
        TITLE,
        ICON,
        &[
            (MENU_OPEN, "Open Cool Tools"),
            (MENU_UPDATE_ALL, "Update all repositories"),
            (MENU_LOCK_VAULT, "Lock Key Vault"),
            (MENU_OUTPUTS, "Open outputs folder"),
            (0, ""),
            (MENU_QUIT, "Quit Cool Tools"),
        ],
        |event| on_ui_thread(move |ui| handle_tray(ui, event)),
    );
    let tray_ok = tray.is_ok();
    TRAY.with(|t| *t.borrow_mut() = tray.ok());

    st.set_desktop_available(tray_ok);
    st.set_close_action(i32::from(state.borrow().close_action.min(2)));
    st.set_start_at_login(desktop::start_at_login());

    st.on_close_action_changed({
        let state = state.clone();
        let w = ui.as_weak();
        move |v| {
            state.borrow_mut().close_action = v.clamp(0, 2) as u8;
            let notice: SharedString = match crate::save_settings(&state.borrow()) {
                Ok(()) => SharedString::new(),
                Err(e) => e.into(),
            };
            if let Some(ui) = w.upgrade() {
                ui.global::<Settings>().set_window_notice(notice);
            }
        }
    });
    st.on_start_at_login_changed({
        let w = ui.as_weak();
        move |on| {
            let Some(ui) = w.upgrade() else { return };
            let st = ui.global::<Settings>();
            match desktop::set_start_at_login(on) {
                Ok(()) => st.set_window_notice(SharedString::new()),
                Err(e) => {
                    st.set_start_at_login(desktop::start_at_login());
                    st.set_window_notice(e.message.into());
                }
            }
        }
    });

    ui.global::<Shell>().on_close_choice({
        let state = state.clone();
        let w = ui.as_weak();
        move |keep, remember| {
            let Some(ui) = w.upgrade() else { return };
            ui.global::<Shell>().set_close_dialog(false);
            if remember {
                let v: u8 = if keep { 1 } else { 2 };
                state.borrow_mut().close_action = v;
                ui.global::<Settings>().set_close_action(i32::from(v));
                if let Err(e) = crate::save_settings(&state.borrow()) {
                    ui.global::<Settings>().set_window_notice(e.into());
                }
            }
            if keep {
                hide_to_tray(&ui);
            } else {
                quit(&ui);
            }
        }
    });

    let w = ui.as_weak();
    ui.window().on_close_requested(move || {
        let Some(ui) = w.upgrade() else {
            let _ = slint::quit_event_loop();
            return CloseRequestResponse::HideWindow;
        };
        let action = CloseAction::from_setting(state.borrow().close_action);
        match on_close(
            action,
            has_tray(),
            crate::syncpilot_vm::has_active_schedule(),
        ) {
            OnClose::Hide => {
                hide_to_tray(&ui);
                CloseRequestResponse::HideWindow
            }
            OnClose::Ask => {
                ui.global::<Shell>().set_close_dialog(true);
                CloseRequestResponse::KeepWindowShown
            }
            OnClose::Quit => {
                quit(&ui);
                CloseRequestResponse::HideWindow
            }
        }
    });
    tray_ok
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_without_tray_always_quits() {
        for a in [CloseAction::Ask, CloseAction::Tray, CloseAction::Quit] {
            assert_eq!(on_close(a, false, true), OnClose::Quit);
        }
    }

    #[test]
    fn ask_only_when_a_schedule_gives_a_reason_to_stay() {
        assert_eq!(on_close(CloseAction::Ask, true, true), OnClose::Ask);
        assert_eq!(on_close(CloseAction::Ask, true, false), OnClose::Quit);
        assert_eq!(on_close(CloseAction::Tray, true, false), OnClose::Hide);
        assert_eq!(on_close(CloseAction::Quit, true, true), OnClose::Quit);
    }

    #[test]
    fn unknown_setting_means_ask() {
        assert_eq!(CloseAction::from_setting(9), CloseAction::Ask);
        assert_eq!(CloseAction::from_setting(1), CloseAction::Tray);
    }

    #[test]
    fn tray_icon_is_a_real_ico() {
        // Reserved 0, type 1 (icon), at least one image.
        assert_eq!(&ICON[..4], &[0, 0, 1, 0]);
        assert!(u16::from_le_bytes([ICON[4], ICON[5]]) >= 1);
    }
}
