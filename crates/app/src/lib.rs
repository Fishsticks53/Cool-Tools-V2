//! The Cool Tools window: shell, navigation, Home, Settings and the
//! JSONLab page. Tool logic lives in the tool crates; this crate only
//! connects it to the Slint UI.

slint::include_modules!();

pub mod agentsync_vm;
pub mod codepack_vm;
pub mod desktop_shell;
pub mod jsonlab_vm;
pub mod keyvault_vm;
pub mod lines;
pub mod markitdown_vm;
pub mod portpilot_vm;
pub mod registry;
pub mod settings;
pub mod syncpilot_vm;

use settings::AppSettings;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::rc::Rc;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Picks the best monospace font that Windows has installed.
fn mono_font() -> &'static str {
    #[cfg(windows)]
    {
        let fonts = std::env::var_os("WINDIR")
            .map(|w| std::path::PathBuf::from(w).join("Fonts"))
            .unwrap_or_default();
        if fonts.join("CascadiaMono.ttf").exists() {
            return "Cascadia Mono";
        }
        "Consolas"
    }
    #[cfg(not(windows))]
    {
        "DejaVu Sans Mono"
    }
}

fn fill_home(ui: &AppWindow) {
    let home = ui.global::<Home>();
    let t = cooltools_platform::clock::now();
    home.set_greeting(cooltools_platform::clock::greeting(t.hour).into());
    home.set_date_text(cooltools_platform::clock::short_date(&t).into());
    let tiles = |group: registry::Group| -> ModelRc<ToolTile> {
        let v: Vec<ToolTile> = registry::TOOLS
            .iter()
            .filter(|t| t.group == group)
            .map(|t| ToolTile {
                page: t.page,
                name: t.name.into(),
                verb: t.verb.into(),
                glyph: t.glyph.into(),
                status: if t.ready {
                    "Ready".into()
                } else {
                    format!("Coming in {}", t.stage).into()
                },
                tone: if t.ready { 1 } else { 0 },
                ready: t.ready,
            })
            .collect();
        ModelRc::new(VecModel::from(v))
    };
    home.set_start_tiles(tiles(registry::Group::Start));
    home.set_order_tiles(tiles(registry::Group::Order));
}

fn fill_nav(ui: &AppWindow) {
    let items: Vec<NavItem> = registry::TOOLS
        .iter()
        .map(|t| NavItem {
            page: t.page,
            label: t.name.into(),
            shortcut: format!("Ctrl+{}", t.page).into(),
            ready: t.ready,
        })
        .collect();
    ui.global::<Nav>()
        .set_tools(ModelRc::new(VecModel::from(items)));
}

fn apply_theme(ui: &AppWindow, mode: u8) {
    ui.global::<Theme>().set_mode(i32::from(mode.min(2)));
    ui.invoke_apply_theme();
}

fn save_settings(s: &AppSettings) -> Result<(), String> {
    cooltools_core::storage::save_json(&cooltools_platform::dirs::settings_file(), s)
        .map_err(|e| e.message)
}

fn install_settings(ui: &AppWindow, state: Rc<RefCell<AppSettings>>) {
    let st = ui.global::<Settings>();
    {
        let s = state.borrow();
        st.set_theme_mode(i32::from(s.theme_mode));
        st.set_outputs_dir(s.outputs_dir().display().to_string().into());
    }
    st.set_data_dir(
        cooltools_platform::dirs::data_dir()
            .display()
            .to_string()
            .into(),
    );
    st.set_version(VERSION.into());

    let w = ui.as_weak();
    st.on_theme_changed({
        let state = state.clone();
        let w = w.clone();
        move |mode| {
            let Some(ui) = w.upgrade() else { return };
            let mode = mode.clamp(0, 2) as u8;
            state.borrow_mut().theme_mode = mode;
            apply_theme(&ui, mode);
            if let Err(e) = save_settings(&state.borrow()) {
                ui.global::<Settings>().set_notice(e.into());
            }
        }
    });
    st.on_open_outputs({
        let state = state.clone();
        let w = w.clone();
        move || {
            let Some(ui) = w.upgrade() else { return };
            let dir = state.borrow().outputs_dir();
            let result = std::fs::create_dir_all(&dir)
                .map_err(|e| cooltools_core::AppError::io("create the folder", &e))
                .and_then(|_| cooltools_platform::shell::open_folder(&dir));
            if let Err(e) = result {
                ui.global::<Settings>().set_notice(e.message.into());
            }
        }
    });
    st.on_open_data({
        let w = w.clone();
        move || {
            let Some(ui) = w.upgrade() else { return };
            let dir = cooltools_platform::dirs::data_dir();
            let result = std::fs::create_dir_all(&dir)
                .map_err(|e| cooltools_core::AppError::io("create the folder", &e))
                .and_then(|_| cooltools_platform::shell::open_folder(&dir));
            if let Err(e) = result {
                ui.global::<Settings>().set_notice(e.message.into());
            }
        }
    });
    st.on_browse_outputs({
        move || {
            let owner = cooltools_platform::dialogs::foreground_owner();
            let w = w.clone();
            // The settings object is not Send, so only the chosen path crosses
            // threads; the UI-thread side reaches the settings via SETTINGS.
            std::thread::spawn(move || {
                let result =
                    cooltools_platform::dialogs::pick_folder(owner, "Choose the outputs folder");
                let _ = w.upgrade_in_event_loop(move |ui| {
                    let st = ui.global::<Settings>();
                    match result {
                        Ok(Some(path)) => SETTINGS.with(|cell| {
                            if let Some(state) = cell.borrow().as_ref() {
                                state.borrow_mut().outputs_dir = Some(path.clone());
                                st.set_outputs_dir(path.display().to_string().into());
                                st.set_notice(match save_settings(&state.borrow()) {
                                    Ok(()) => SharedString::new(),
                                    Err(e) => e.into(),
                                });
                            }
                        }),
                        Ok(None) => {}
                        Err(e) => st.set_notice(e.message.into()),
                    }
                });
            });
        }
    });
}

/// The outputs folder from the current settings.
pub fn outputs_dir() -> std::path::PathBuf {
    SETTINGS.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|s| s.borrow().outputs_dir())
            .unwrap_or_else(cooltools_platform::dirs::default_outputs_dir)
    })
}

thread_local! {
    // Lets worker-thread results (delivered on the UI thread) reach the settings.
    static SETTINGS: RefCell<Option<Rc<RefCell<AppSettings>>>> = const { RefCell::new(None) };
}

/// Builds the window and runs the event loop until the user quits. With
/// `--background` (used when starting at sign-in) the window stays in the
/// tray until opened.
pub fn run() -> Result<(), slint::PlatformError> {
    if !desktop_shell::claim_single_instance() {
        // Another copy is running and has been asked to come forward.
        return Ok(());
    }
    let background = std::env::args().skip(1).any(|a| a == "--background");
    let ui = AppWindow::new()?;
    setup(&ui);
    let state = SETTINGS
        .with(|cell| cell.borrow().clone())
        .unwrap_or_default();
    let has_tray = desktop_shell::install(&ui, state);
    if !(background && has_tray) {
        ui.show()?;
    }
    slint::run_event_loop_until_quit()
}

/// Loads settings and wires every page. Separate from [`run`] so headless
/// screenshots can use the same start-up path.
pub fn setup(ui: &AppWindow) {
    let ui = ui.clone_strong();

    let (loaded, settings_notice) = match cooltools_core::storage::load_json::<AppSettings>(
        &cooltools_platform::dirs::settings_file(),
    ) {
        Ok(cooltools_core::storage::Loaded::Recovered { value, backup }) => (
            value,
            format!(
                "Your settings file was damaged, so defaults are in use. The old file was kept as {}.",
                backup.display()
            ),
        ),
        Ok(l) => (l.into_value(), String::new()),
        Err(e) => (AppSettings::default(), e.message),
    };
    let state = Rc::new(RefCell::new(loaded));
    SETTINGS.with(|cell| *cell.borrow_mut() = Some(state.clone()));

    let theme = ui.global::<Theme>();
    theme.set_mono_font(mono_font().into());
    ui.invoke_capture_system_theme();
    apply_theme(&ui, state.borrow().theme_mode);

    fill_nav(&ui);
    fill_home(&ui);
    install_settings(&ui, state.clone());
    ui.global::<Settings>().set_notice(settings_notice.into());
    jsonlab_vm::install(&ui);
    codepack_vm::install(&ui);
    agentsync_vm::install(&ui);
    syncpilot_vm::install(&ui);
    portpilot_vm::install(&ui);
    keyvault_vm::install(&ui);
    markitdown_vm::install(&ui);

    let nav = ui.global::<Nav>();
    let w = ui.as_weak();
    nav.on_navigate(move |page| {
        let Some(ui) = w.upgrade() else { return };
        let nav = ui.global::<Nav>();
        nav.set_page(page.clamp(0, 8));
        nav.set_status("Ready".into());
        if page == 0 {
            fill_home(&ui);
        }
        if page == keyvault_vm::PAGE {
            keyvault_vm::on_show(&ui);
        }
        if page == portpilot_vm::PAGE {
            portpilot_vm::on_show(&ui);
        }
    });
    let w = ui.as_weak();
    ui.global::<Home>().on_open_page(move |page| {
        if let Some(ui) = w.upgrade() {
            ui.global::<Nav>().invoke_navigate(page);
        }
    });
}
