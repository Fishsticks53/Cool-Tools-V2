//! Desktop integration (stage 7): one running copy of Cool Tools, a
//! notification-area (tray) icon with a menu and balloon notices, and
//! starting at sign-in through the per-user Run key.

use cooltools_core::error::Result;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Instance {
    /// This is the only copy; it was registered.
    Primary,
    /// Another copy was already running and has been asked to show itself.
    Secondary,
}

/// Makes this the single running copy. If another copy runs, it is asked
/// to come to the front and `Secondary` is returned so this one can exit.
/// `on_activate` runs (on a background thread) whenever a later copy asks.
pub fn claim_single_instance(on_activate: impl Fn() + Send + 'static) -> Instance {
    #[cfg(windows)]
    {
        crate::windows_desktop::claim_single_instance(Box::new(on_activate))
    }
    #[cfg(not(windows))]
    {
        let _ = on_activate;
        Instance::Primary
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayEvent {
    /// The icon was clicked: show the window.
    Open,
    /// A menu item was chosen.
    Menu(u32),
    /// The last balloon notice was clicked.
    NoticeClicked,
}

/// The tray icon; removed when dropped.
pub struct Tray {
    #[cfg(windows)]
    inner: crate::windows_desktop::TrayHandle,
}

impl Tray {
    /// Shows a balloon notice from the tray icon.
    pub fn notify(&self, title: &str, body: &str) {
        #[cfg(windows)]
        self.inner.notify(title, body);
        #[cfg(not(windows))]
        let _ = (title, body);
    }
}

/// Adds the tray icon. `items` are (id, label) menu entries; an empty label
/// is a separator. `icon_ico` is a whole `.ico` file. Events arrive on a
/// background thread.
pub fn start_tray(
    tooltip: &str,
    icon_ico: &'static [u8],
    items: &[(u32, &str)],
    on_event: impl Fn(TrayEvent) + Send + 'static,
) -> Result<Tray> {
    #[cfg(windows)]
    {
        crate::windows_desktop::start_tray(tooltip, icon_ico, items, Box::new(on_event))
            .map(|inner| Tray { inner })
    }
    #[cfg(not(windows))]
    {
        let _ = (tooltip, icon_ico, items, on_event);
        Err(cooltools_core::AppError::unsupported(
            "The tray icon is only available on Windows",
        ))
    }
}

/// Whether Cool Tools starts when the user signs in.
pub fn start_at_login() -> bool {
    #[cfg(windows)]
    {
        crate::windows_desktop::start_at_login()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Turns starting at sign-in on (with `--background`, so it opens in the
/// tray) or off.
pub fn set_start_at_login(on: bool) -> Result<()> {
    #[cfg(windows)]
    {
        crate::windows_desktop::set_start_at_login(on)
    }
    #[cfg(not(windows))]
    {
        let _ = on;
        Err(cooltools_core::AppError::unsupported(
            "Starting at sign-in is only available on Windows",
        ))
    }
}

/// Restores and brings forward this process's window titled `title` (used
/// when a second copy asks the first one to show itself).
pub fn focus_own_window(title: &str) {
    #[cfg(windows)]
    crate::windows_desktop::focus_own_window(title);
    #[cfg(not(windows))]
    let _ = title;
}
