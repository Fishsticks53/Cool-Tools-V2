//! Headless screenshots of the UI with Slint's software renderer, for
//! checking layout on machines without a display (CI, Linux containers).
//!
//! `cargo run -p cooltools --example snapshot -- <out-dir>` writes PPM files.

use cooltools::jsonlab_vm::load_for_snapshot;
use cooltools::{AppWindow, JsonLab, Nav, Theme};
use cooltools_jsonlab::actions::Action;
use slint::ComponentHandle;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType, Rgb565Pixel};
use slint::platform::{Platform, WindowAdapter};
use std::rc::Rc;

const W: u32 = 1280;
const H: u32 = 800;

struct Headless(Rc<MinimalSoftwareWindow>);

/// Screenshots only: stands in for DPAPI. Not protection of any kind.
struct DemoProtector;

impl cooltools_keyvault::Protector for DemoProtector {
    fn protect(&self, key: &[u8]) -> cooltools_core::error::Result<Vec<u8>> {
        Ok(key.to_vec())
    }
    fn unprotect(&self, blob: &[u8]) -> cooltools_core::error::Result<zeroize::Zeroizing<Vec<u8>>> {
        Ok(zeroize::Zeroizing::new(blob.to_vec()))
    }
}

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }
}

fn save(window: &MinimalSoftwareWindow, path: &std::path::Path) {
    let mut buf = vec![Rgb565Pixel::default(); (W * H) as usize];
    // Two passes: property changes made since the last frame are only
    // picked up by the renderer's dirty tracking on the following frame.
    for _ in 0..2 {
        slint::platform::update_timers_and_animations();
        window.request_redraw();
        window.draw_if_needed(|r| {
            r.render(&mut buf, W as usize);
        });
    }
    let mut out = format!("P6\n{W} {H}\n255\n").into_bytes();
    for p in &buf {
        let v = p.0;
        let r = ((v >> 11) & 0x1f) as u8;
        let g = ((v >> 5) & 0x3f) as u8;
        let b = (v & 0x1f) as u8;
        out.extend_from_slice(&[
            (r << 3) | (r >> 2),
            (g << 2) | (g >> 4),
            (b << 3) | (b >> 2),
        ]);
    }
    std::fs::write(path, out).expect("write snapshot");
    println!("wrote {}", path.display());
}

fn main() {
    let dir = std::path::PathBuf::from(
        std::env::args()
            .nth(1)
            .unwrap_or_else(|| "snapshots".into()),
    );
    std::fs::create_dir_all(&dir).unwrap();
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    window.set_size(slint::PhysicalSize::new(W, H));
    slint::platform::set_platform(Box::new(Headless(window.clone()))).unwrap();

    let ui = AppWindow::new().unwrap();
    ui.show().unwrap();
    // Run the normal start-up wiring without entering the event loop.
    cooltools::setup(&ui);

    let sample = r#"{"name":"Cool Tools","version":2,"tags":["offline","local-first"],"server":{"host":"127.0.0.1","port":8765,"debug":null},"items":[{"id":1,"price":8.95},{"id":2,"price":12.99}]}"#;

    for (mode, suffix) in [(1, "dark"), (2, "light")] {
        ui.global::<Theme>().set_mode(mode);
        ui.invoke_apply_theme();
        ui.global::<Nav>().invoke_navigate(0);
        slint::platform::update_timers_and_animations();
        save(&window, &dir.join(format!("home-{suffix}.ppm")));

        ui.global::<Nav>().invoke_navigate(3);
        load_for_snapshot(&ui, sample, Some(Action::Format));
        slint::platform::update_timers_and_animations();
        save(&window, &dir.join(format!("jsonlab-{suffix}.ppm")));
    }

    // Large document: viewer path.
    let mut big = String::from("[\n");
    for i in 0..20_000 {
        big.push_str(&format!("  {{\"id\": {i}, \"name\": \"item {i}\"}},\n"));
    }
    big.push_str("  {}\n]");
    ui.global::<Theme>().set_mode(1);
    ui.invoke_apply_theme();
    load_for_snapshot(&ui, &big, Some(Action::Minify));
    save(&window, &dir.join("jsonlab-large.ppm"));

    // Error banner.
    load_for_snapshot(
        &ui,
        "{\n  \"title\": \"Cool Tools\",,\n}",
        Some(Action::Format),
    );
    save(&window, &dir.join("jsonlab-error.ppm"));

    // Query and diff modes.
    load_for_snapshot(&ui, sample, None);
    let jl = ui.global::<JsonLab>();
    jl.set_mode(1);
    jl.set_query_text("$..price".into());
    save(&window, &dir.join("jsonlab-query.ppm"));
    jl.set_mode(2);
    save(&window, &dir.join("jsonlab-diff.ppm"));

    ui.global::<Nav>().invoke_navigate(8);
    save(&window, &dir.join("settings.ppm"));
    // The Window section only shows where the tray exists (Windows).
    ui.global::<cooltools::Settings>()
        .set_desktop_available(true);
    save(&window, &dir.join("settings-window.ppm"));
    ui.global::<cooltools::Shell>().set_close_dialog(true);
    save(&window, &dir.join("close-question.ppm"));
    ui.global::<cooltools::Shell>().set_close_dialog(false);
    ui.global::<cooltools::Settings>()
        .set_desktop_available(false);
    ui.global::<Nav>().invoke_navigate(1);
    save(&window, &dir.join("codepack-empty.ppm"));
    let here = std::env::current_dir().unwrap();
    cooltools::codepack_vm::inspect_for_snapshot(&ui, &here);
    save(&window, &dir.join("codepack.ppm"));
    let proj = std::env::temp_dir().join("cooltools-agentsync-demo");
    let _ = std::fs::create_dir_all(&proj);
    std::fs::write(
        proj.join("AGENTS.md"),
        "# Team rules\n\nUse 4-space indents.\n",
    )
    .unwrap();
    ui.global::<Nav>().invoke_navigate(2);
    cooltools::agentsync_vm::set_project_for_snapshot(&ui, &proj);
    ui.global::<cooltools::AgentSync>().set_editor_text(
        "- Make small, focused changes.\n- Run the tests before saying you're done.".into(),
    );
    ui.global::<cooltools::AgentSync>().invoke_editor_edited(
        "- Make small, focused changes.\n- Run the tests before saying you're done.".into(),
    );
    save(&window, &dir.join("agentsync.ppm"));
    ui.global::<cooltools::AgentSync>().set_tab(2);
    ui.global::<cooltools::AgentSync>().invoke_tab_changed(2);
    ui.global::<cooltools::AgentSync>()
        .invoke_preview_changed(1);
    cooltools::agentsync_vm::review_for_snapshot(&ui);
    ui.global::<cooltools::AgentSync>().set_review_tab(1);
    ui.global::<cooltools::AgentSync>()
        .invoke_review_tab_changed(1);
    save(&window, &dir.join("agentsync-review.ppm"));
    ui.global::<Nav>().invoke_navigate(7);
    save(&window, &dir.join("syncpilot-empty.ppm"));
    cooltools::syncpilot_vm::discover_for_snapshot(&ui);
    save(&window, &dir.join("syncpilot-discover.ppm"));
    cooltools::syncpilot_vm::load_for_snapshot(&ui, None);
    save(&window, &dir.join("syncpilot.ppm"));
    cooltools::syncpilot_vm::load_for_snapshot(&ui, Some(4));
    save(&window, &dir.join("syncpilot-detail.ppm"));
    ui.global::<Theme>().set_mode(2);
    ui.invoke_apply_theme();
    save(&window, &dir.join("syncpilot-detail-light.ppm"));
    ui.global::<Theme>().set_mode(1);
    ui.invoke_apply_theme();
    // PortPilot with a few real listeners owned by this process.
    let _l1 = std::net::TcpListener::bind("127.0.0.1:5173").ok();
    let _l2 = std::net::TcpListener::bind("0.0.0.0:8000").ok();
    let _l3 = std::net::UdpSocket::bind("127.0.0.1:5353").ok();
    let web = std::env::temp_dir().join("cooltools-portpilot-demo");
    let _ = std::fs::create_dir_all(&web);
    let _ = std::fs::write(web.join("package.json"), r#"{"name":"demo-web"}"#);
    let mut server = std::process::Command::new("python3")
        .args(["-m", "http.server", "8765", "--bind", "127.0.0.1"])
        .current_dir(&web)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok();
    std::thread::sleep(std::time::Duration::from_millis(800));
    ui.global::<Nav>().set_page(5);
    cooltools::portpilot_vm::refresh_for_snapshot(&ui, None);
    ui.global::<cooltools::PortPilot>().set_proto_filter(0);
    ui.global::<cooltools::PortPilot>().invoke_proto_changed(0);
    save(&window, &dir.join("portpilot.ppm"));
    cooltools::portpilot_vm::refresh_for_snapshot(&ui, Some(5173));
    save(&window, &dir.join("portpilot-detail.ppm"));
    cooltools::portpilot_vm::refresh_for_snapshot(&ui, Some(8765));
    ui.global::<cooltools::PortPilot>().invoke_ask_end(2);
    save(&window, &dir.join("portpilot-confirm.ppm"));
    if let Some(s) = server.as_mut() {
        let _ = s.kill();
        let _ = s.wait();
    }
    ui.global::<Theme>().set_mode(2);
    ui.invoke_apply_theme();
    save(&window, &dir.join("portpilot-light.ppm"));
    ui.global::<Theme>().set_mode(1);
    ui.invoke_apply_theme();
    // Key Vault with a throwaway vault and a stand-in for DPAPI.
    ui.global::<Nav>().invoke_navigate(4);
    save(&window, &dir.join("keyvault-new.ppm"));
    let vault_dir =
        std::env::temp_dir().join(format!("cooltools-vault-demo-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&vault_dir);
    cooltools::keyvault_vm::use_vault_for_snapshot(
        &ui,
        &vault_dir,
        Box::new(DemoProtector),
        &[
            ("Production", "OpenAI", "work, billing"),
            ("Development", "OpenAI", "work"),
            ("Personal token", "GitHub", ""),
            ("Sandbox", "Stripe", "test"),
        ],
    );
    save(&window, &dir.join("keyvault.ppm"));
    ui.global::<cooltools::KeyVault>().invoke_reveal();
    save(&window, &dir.join("keyvault-reveal.ppm"));
    ui.global::<cooltools::KeyVault>().invoke_add();
    save(&window, &dir.join("keyvault-add.ppm"));
    cooltools::keyvault_vm::lock_for_snapshot(&ui);
    save(&window, &dir.join("keyvault-locked.ppm"));
    let _ = std::fs::remove_dir_all(&vault_dir);
    // MarkItDown with a few generated documents.
    ui.global::<Nav>().invoke_navigate(6);
    save(&window, &dir.join("markitdown-empty.ppm"));
    let docs = std::env::temp_dir().join(format!("cooltools-md-demo-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&docs);
    let html = docs.join("release-notes.html");
    std::fs::write(&html, "<html><head><title>Release notes</title></head><body><h2>Version 5</h2><p>Cool Tools is now a <b>native Windows app</b>. Highlights:</p><ul><li>Faster start-up</li><li>PortPilot and Key Vault</li></ul><table><tr><th>Tool</th><th>Status</th></tr><tr><td>JSONLab</td><td>Ready</td></tr><tr><td>MarkItDown</td><td>Ready</td></tr></table></body></html>").unwrap();
    let csv = docs.join("prices.csv");
    std::fs::write(&csv, "item,price\ntea,3.50\ncoffee,4.00\n").unwrap();
    let pic = docs.join("photo.png");
    std::fs::write(&pic, [0u8; 8]).unwrap();
    cooltools::markitdown_vm::convert_for_snapshot(&ui, &[html, csv, pic], &docs.join("out"));
    save(&window, &dir.join("markitdown.ppm"));
    ui.global::<cooltools::MarkItDown>().invoke_toggle_formats();
    save(&window, &dir.join("markitdown-formats.ppm"));
    let _ = std::fs::remove_dir_all(&docs);
}
