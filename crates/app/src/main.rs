// No console window in release builds on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> Result<(), slint::PlatformError> {
    if std::env::args()
        .skip(1)
        .any(|a| a == "--remove-start-at-login")
    {
        // Run by the uninstaller: delete the sign-in entry and exit without
        // opening a window. A missing entry is fine.
        let _ = cooltools_platform::desktop::set_start_at_login(false);
        return Ok(());
    }
    cooltools::run()
}
