//! Key Vault view-model. The vault and its key live on the UI thread only;
//! Windows Hello runs on a worker thread because it blocks. A one-second
//! timer enforces the session limits, locks when Windows locks, hides a
//! revealed value after 10 s and clears a copied one after 30 s.

use crate::{AppWindow, KeyVault, Nav, SecretRow};
use cooltools_keyvault::session::LockReason;
use cooltools_keyvault::vault::{Dpapi, Meta, State as VState};
use cooltools_keyvault::{Protector, SecretValue, Vault};
use cooltools_platform::secure::{self, HelloResult, HelloStatus};
use cooltools_platform::{clock, dialogs};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::path::PathBuf;

pub const PAGE: i32 = 4;
const REVEAL_SECONDS: u64 = 10;
const CLIPBOARD_SECONDS: u64 = 30;

enum Form {
    Add,
    Edit(String),
}

struct State {
    dir: PathBuf,
    vault: Option<Vault>,
    protector: Box<dyn Protector>,
    search: String,
    selected: Option<String>,
    /// The secret id behind each row (None for service headings).
    row_ids: Vec<Option<String>>,
    reveal: Option<(String, SecretValue, u64)>,
    clip: Option<(SecretValue, u64)>,
    form: Option<Form>,
    confirm_delete: bool,
    busy: bool,
    timer: Option<slint::Timer>,
}

impl Default for State {
    fn default() -> Self {
        State {
            dir: PathBuf::new(),
            vault: None,
            protector: Box::new(Dpapi),
            search: String::new(),
            selected: None,
            row_ids: Vec::new(),
            reveal: None,
            clip: None,
            form: None,
            confirm_delete: false,
            busy: false,
            timer: None,
        }
    }
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn local_date_time(secs: u64) -> String {
    let t = (secs as i64 + clock::utc_offset_seconds()).max(0) as u64;
    let lt = clock::from_unix_utc(t);
    format!("{} {:02}:{:02}", clock::short_date(&lt), lt.hour, lt.minute)
}

fn hello_note(s: HelloStatus) -> (&'static str, bool) {
    match s {
        HelloStatus::Available => ("", true),
        HelloStatus::NoDevice => (
            "Windows Hello isn't available on this PC, so the vault can't be opened here.",
            false,
        ),
        HelloStatus::NotSetUp => (
            "Set up Windows Hello first (a PIN is enough) in Settings › Accounts › Sign-in options, then come back.",
            false,
        ),
        HelloStatus::DisabledByPolicy => (
            "Windows Hello is turned off by your organisation's policy, so the vault can't be opened.",
            false,
        ),
        HelloStatus::Busy => ("Windows Hello is busy. Try again in a moment.", true),
        HelloStatus::Unknown => ("", true),
    }
}

fn hello_failure(r: HelloResult) -> &'static str {
    match r {
        HelloResult::Verified => "",
        HelloResult::Canceled => "Windows Hello was cancelled, so the vault stayed locked.",
        HelloResult::RetriesExhausted => {
            "Windows Hello stopped after too many tries. Wait a moment and try again."
        }
        HelloResult::Busy => "Windows Hello is busy. Try again in a moment.",
        HelloResult::NotSetUp => {
            "Set up Windows Hello first (a PIN is enough) in Settings › Accounts › Sign-in options."
        }
        HelloResult::NoDevice => "Windows Hello isn't available on this PC.",
        HelloResult::DisabledByPolicy => {
            "Windows Hello is turned off by your organisation's policy."
        }
        HelloResult::Unknown => {
            "Windows Hello couldn't confirm it's you, so the vault stayed locked."
        }
    }
}

fn matches(m: &Meta, q: &str) -> bool {
    let q = q.trim().to_lowercase();
    q.is_empty()
        || q.split_whitespace().all(|w| {
            m.name.to_lowercase().contains(w)
                || m.service.to_lowercase().contains(w)
                || m.tags.iter().any(|t| t.to_lowercase().contains(w))
        })
}

fn clear_reveal(ui: &AppWindow) {
    with(|s| s.reveal = None);
    let kv = ui.global::<KeyVault>();
    kv.set_d_revealed(SharedString::new());
    kv.set_reveal_left(0);
}

fn render(ui: &AppWindow) {
    let kv = ui.global::<KeyVault>();
    with(|s| {
        let state = match &s.vault {
            None => 3,
            Some(v) => match v.state() {
                VState::NotCreated => 0,
                VState::Locked => 1,
                VState::Unlocked => 2,
            },
        };
        kv.set_state(state);
        kv.set_busy(s.busy);
        let list = s.vault.as_ref().map(|v| v.list()).unwrap_or_default();
        let n = list.len();
        kv.set_summary(
            match n {
                0 => "Your vault is empty.".to_string(),
                1 => "1 secret is inside.".to_string(),
                n => format!("{n} secrets are inside."),
            }
            .into(),
        );
        if state != 2 {
            s.row_ids.clear();
            kv.set_rows(model(Vec::new()));
            kv.set_selected(-1);
            return;
        }
        let mut rows = Vec::new();
        s.row_ids.clear();
        let mut last_service: Option<String> = None;
        for m in list.iter().filter(|m| matches(m, &s.search)) {
            if last_service.as_deref().map(str::to_lowercase) != Some(m.service.to_lowercase()) {
                rows.push(SecretRow {
                    heading: true,
                    name: m.service.to_uppercase().into(),
                    detail: SharedString::new(),
                });
                s.row_ids.push(None);
                last_service = Some(m.service.clone());
            }
            rows.push(SecretRow {
                heading: false,
                name: m.name.clone().into(),
                detail: m.tags.join(", ").into(),
            });
            s.row_ids.push(Some(m.id.clone()));
        }
        kv.set_rows(model(rows));
        if s.selected
            .as_ref()
            .is_some_and(|id| !list.iter().any(|m| &m.id == id))
        {
            s.selected = None;
        }
        let sel = s
            .selected
            .as_ref()
            .and_then(|id| s.row_ids.iter().position(|r| r.as_ref() == Some(id)));
        kv.set_selected(sel.map(|i| i as i32).unwrap_or(-1));
        if let Some(m) = s
            .selected
            .as_ref()
            .and_then(|id| list.iter().find(|m| &m.id == id))
        {
            kv.set_d_name(m.name.clone().into());
            kv.set_d_service(m.service.clone().into());
            kv.set_d_tags(model(m.tags.iter().map(SharedString::from).collect()));
            kv.set_d_updated(format!("updated {}", local_date_time(m.updated)).into());
            // A fixed mask, so the length isn't shown either.
            kv.set_d_masked("••••••••••••••••".into());
        }
        kv.set_confirm_delete(s.confirm_delete);
        kv.set_form_visible(s.form.is_some());
        kv.set_form_edit(matches!(s.form, Some(Form::Edit(_))));
        if let Some(v) = &s.vault {
            kv.set_lock_text(lock_text(v.remaining(now())).into());
        }
    });
}

fn lock_text(remaining: Option<u64>) -> String {
    match remaining {
        Some(r) => format!("Locks in {}:{:02}", r / 60, r % 60),
        None => String::new(),
    }
}

fn on_locked(ui: &AppWindow, why: &str) {
    clear_reveal(ui);
    with(|s| {
        s.form = None;
        s.confirm_delete = false;
        s.selected = None;
    });
    let kv = ui.global::<KeyVault>();
    kv.set_f_value(SharedString::new());
    if !why.is_empty() {
        kv.set_notice(why.into());
    }
    render(ui);
}

fn show_error(ui: &AppWindow, msg: String) {
    ui.global::<KeyVault>().set_error_text(msg.into());
}

/// Checks Windows Hello on a worker thread and updates the hint.
fn refresh_hello(ui: &AppWindow) {
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let status = secure::hello_status();
        let _ = weak.upgrade_in_event_loop(move |ui| {
            let (note, ok) = hello_note(status);
            let kv = ui.global::<KeyVault>();
            kv.set_hello_note(note.into());
            kv.set_hello_ok(ok);
        });
    });
}

/// Runs Windows Hello, then `then` on the UI thread if it verified.
fn with_hello(ui: &AppWindow, message: &'static str, then: fn(&AppWindow)) {
    if with(|s| std::mem::replace(&mut s.busy, true)) {
        return;
    }
    render(ui);
    let owner = dialogs::foreground_owner();
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let result = match secure::hello_status() {
            HelloStatus::Available | HelloStatus::Unknown | HelloStatus::Busy => {
                secure::hello_verify(owner, message)
            }
            HelloStatus::NoDevice => Ok(HelloResult::NoDevice),
            HelloStatus::NotSetUp => Ok(HelloResult::NotSetUp),
            HelloStatus::DisabledByPolicy => Ok(HelloResult::DisabledByPolicy),
        };
        let _ = weak.upgrade_in_event_loop(move |ui| {
            with(|s| s.busy = false);
            match result {
                Ok(HelloResult::Verified) => then(&ui),
                Ok(r) => show_error(&ui, hello_failure(r).into()),
                Err(e) => show_error(&ui, e.message),
            }
            render(&ui);
        });
    });
}

fn do_create(ui: &AppWindow) {
    let r = with(|s| {
        let State {
            vault, protector, ..
        } = s;
        match vault {
            Some(v) => v.create(protector.as_ref(), now()),
            None => Ok(()),
        }
    });
    match r {
        Ok(()) => ui
            .global::<KeyVault>()
            .set_notice("Your vault is ready. Add your first secret.".into()),
        Err(e) => show_error(ui, e.message),
    }
}

fn do_unlock(ui: &AppWindow) {
    let r = with(|s| {
        let State {
            vault, protector, ..
        } = s;
        match vault {
            Some(v) => v.unlock(protector.as_ref(), now()),
            None => Ok(()),
        }
    });
    if let Err(e) = r {
        show_error(ui, e.message);
    } else {
        ui.global::<KeyVault>().set_error_text(SharedString::new());
    }
}

fn tick(ui: &AppWindow) {
    let t = now();
    let on_page = ui.global::<Nav>().get_page() == PAGE;
    // Session limits and Windows lock.
    let reason = with(|s| {
        let v = s.vault.as_mut()?;
        if v.state() != VState::Unlocked {
            return None;
        }
        if secure::workstation_locked() {
            v.lock();
            return Some("The vault locked because Windows was locked.");
        }
        v.tick(t).map(|r| match r {
            LockReason::Idle => "The vault locked after 10 minutes without use.",
            LockReason::HardLimit => "The vault locked after 30 minutes. Unlock it again to go on.",
        })
    });
    if let Some(why) = reason {
        on_locked(ui, why);
    }
    // Revealed value: hide after 10 s or when leaving the page.
    let reveal = with(|s| s.reveal.as_ref().map(|(_, _, until)| *until));
    if let Some(until) = reveal {
        if t >= until || !on_page {
            clear_reveal(ui);
        } else {
            ui.global::<KeyVault>()
                .set_reveal_left(until.saturating_sub(t) as i32);
        }
    }
    // Copied value: clear the clipboard after 30 s if it still holds it.
    let clip_until = with(|s| s.clip.as_ref().map(|(_, until)| *until));
    if let Some(until) = clip_until {
        if t >= until {
            if let Some((value, _)) = with(|s| s.clip.take()) {
                let _ = secure::clear_clipboard_if(value.expose());
            }
            ui.global::<KeyVault>().set_copy_left(0);
        } else {
            ui.global::<KeyVault>()
                .set_copy_left(until.saturating_sub(t) as i32);
        }
    }
    let remaining = with(|s| s.vault.as_ref().and_then(|v| v.remaining(t)));
    ui.global::<KeyVault>()
        .set_lock_text(lock_text(remaining).into());
}

fn touch() {
    with(|s| {
        if let Some(v) = &mut s.vault {
            v.touch(now());
        }
    });
}

fn parse_tags(t: &str) -> Vec<String> {
    t.split(',')
        .map(|x| x.trim().to_string())
        .filter(|x| !x.is_empty())
        .collect()
}

/// Called when the page opens.
pub fn on_show(ui: &AppWindow) {
    refresh_hello(ui);
    render(ui);
}

pub fn install(ui: &AppWindow) {
    let dir = cooltools_platform::dirs::data_dir().join("vault");
    let opened = Vault::open(&dir);
    let kv = ui.global::<KeyVault>();
    match opened {
        Ok(v) => with(|s| s.vault = Some(v)),
        Err(e) => kv.set_error_text(e.message.into()),
    }
    with(|s| s.dir = dir);
    render(ui);

    let w = ui.as_weak();
    kv.on_create(move || {
        if let Some(ui) = w.upgrade() {
            with_hello(
                &ui,
                "Confirm it's you to create your Cool Tools vault",
                do_create,
            );
        }
    });
    let w = ui.as_weak();
    kv.on_unlock(move || {
        if let Some(ui) = w.upgrade() {
            with_hello(&ui, "Unlock your Cool Tools Key Vault", do_unlock);
        }
    });
    let w = ui.as_weak();
    kv.on_lock_now(move || {
        let Some(ui) = w.upgrade() else { return };
        with(|s| {
            if let Some(v) = &mut s.vault {
                v.lock();
            }
        });
        on_locked(&ui, "");
    });
    let w = ui.as_weak();
    kv.on_search_edited(move |t| {
        let Some(ui) = w.upgrade() else { return };
        with(|s| s.search = t.to_string());
        render(&ui);
    });
    let w = ui.as_weak();
    kv.on_select(move |row| {
        let Some(ui) = w.upgrade() else { return };
        let id = with(|s| s.row_ids.get(row.max(0) as usize).cloned().flatten());
        let Some(id) = id else { return };
        clear_reveal(&ui);
        touch();
        with(|s| {
            s.selected = Some(id);
            s.form = None;
            s.confirm_delete = false;
        });
        render(&ui);
    });
    let w = ui.as_weak();
    kv.on_reveal(move || {
        let Some(ui) = w.upgrade() else { return };
        let r = with(|s| {
            let id = s.selected.clone()?;
            let v = s.vault.as_mut()?;
            Some(v.reveal(&id, now()).map(|val| (id, val)))
        });
        match r {
            Some(Ok((id, value))) => {
                let kv = ui.global::<KeyVault>();
                kv.set_d_revealed(value.expose().into());
                kv.set_reveal_left(REVEAL_SECONDS as i32);
                with(|s| s.reveal = Some((id, value, now() + REVEAL_SECONDS)));
            }
            Some(Err(e)) => {
                show_error(&ui, e.message);
                render(&ui);
            }
            None => {}
        }
    });
    let w = ui.as_weak();
    kv.on_hide(move || {
        if let Some(ui) = w.upgrade() {
            clear_reveal(&ui);
        }
    });
    let w = ui.as_weak();
    kv.on_copy(move || {
        let Some(ui) = w.upgrade() else { return };
        let r = with(|s| {
            let id = s.selected.clone()?;
            Some(s.vault.as_mut()?.reveal(&id, now()))
        });
        match r {
            Some(Ok(value)) => match secure::copy_secret(value.expose()) {
                Ok(()) => {
                    ui.global::<KeyVault>()
                        .set_copy_left(CLIPBOARD_SECONDS as i32);
                    ui.global::<Nav>().set_status(
                        "Copied. The clipboard clears in 30 seconds and the value stays out of clipboard history."
                            .into(),
                    );
                    with(|s| s.clip = Some((value, now() + CLIPBOARD_SECONDS)));
                }
                Err(e) => show_error(&ui, e.message),
            },
            Some(Err(e)) => {
                show_error(&ui, e.message);
                render(&ui);
            }
            None => {}
        }
    });
    let w = ui.as_weak();
    kv.on_add(move || {
        let Some(ui) = w.upgrade() else { return };
        touch();
        clear_reveal(&ui);
        let kv = ui.global::<KeyVault>();
        kv.set_f_name(SharedString::new());
        kv.set_f_service(SharedString::new());
        kv.set_f_tags(SharedString::new());
        kv.set_f_value(SharedString::new());
        with(|s| {
            s.form = Some(Form::Add);
            s.confirm_delete = false;
        });
        render(&ui);
    });
    let w = ui.as_weak();
    kv.on_edit(move || {
        let Some(ui) = w.upgrade() else { return };
        touch();
        clear_reveal(&ui);
        let meta = with(|s| {
            let id = s.selected.clone()?;
            s.vault.as_ref()?.list().into_iter().find(|m| m.id == id)
        });
        let Some(m) = meta else { return };
        let kv = ui.global::<KeyVault>();
        kv.set_f_name(m.name.into());
        kv.set_f_service(m.service.into());
        kv.set_f_tags(m.tags.join(", ").into());
        kv.set_f_value(SharedString::new());
        with(|s| s.form = Some(Form::Edit(m.id)));
        render(&ui);
    });
    let w = ui.as_weak();
    kv.on_cancel_form(move || {
        let Some(ui) = w.upgrade() else { return };
        ui.global::<KeyVault>().set_f_value(SharedString::new());
        with(|s| s.form = None);
        render(&ui);
    });
    let w = ui.as_weak();
    kv.on_save_form(move || {
        let Some(ui) = w.upgrade() else { return };
        let kv = ui.global::<KeyVault>();
        let (name, service, tags) = (
            kv.get_f_name().to_string(),
            kv.get_f_service().to_string(),
            parse_tags(&kv.get_f_tags()),
        );
        let value = SecretValue::new(kv.get_f_value().to_string());
        let r = with(|s| {
            let form = s.form.as_ref()?;
            let v = s.vault.as_mut()?;
            Some(match form {
                Form::Add => v.add(&name, &service, &tags, value.expose(), now()),
                Form::Edit(id) => {
                    let new_value = (!value.is_empty()).then(|| value.expose());
                    v.update(id, &name, &service, &tags, new_value, now())
                        .map(|_| id.clone())
                }
            })
        });
        match r {
            Some(Ok(id)) => {
                kv.set_f_value(SharedString::new());
                kv.set_error_text(SharedString::new());
                with(|s| {
                    s.form = None;
                    s.selected = Some(id);
                });
                render(&ui);
            }
            Some(Err(e)) => {
                show_error(&ui, e.message);
                render(&ui);
            }
            None => {}
        }
    });
    let w = ui.as_weak();
    kv.on_ask_delete(move || {
        let Some(ui) = w.upgrade() else { return };
        touch();
        with(|s| s.confirm_delete = true);
        render(&ui);
    });
    let w = ui.as_weak();
    kv.on_cancel_delete(move || {
        let Some(ui) = w.upgrade() else { return };
        with(|s| s.confirm_delete = false);
        render(&ui);
    });
    let w = ui.as_weak();
    kv.on_delete(move || {
        let Some(ui) = w.upgrade() else { return };
        clear_reveal(&ui);
        let r = with(|s| {
            let id = s.selected.clone()?;
            Some(s.vault.as_mut()?.delete(&id, now()))
        });
        with(|s| s.confirm_delete = false);
        match r {
            Some(Ok(())) => {
                let name = ui.global::<KeyVault>().get_d_name();
                ui.global::<KeyVault>()
                    .set_notice(format!("Deleted {name}.").into());
                with(|s| s.selected = None);
            }
            Some(Err(e)) => show_error(&ui, e.message),
            None => {}
        }
        render(&ui);
    });
    let w = ui.as_weak();
    kv.on_dismiss_error(move || {
        if let Some(ui) = w.upgrade() {
            ui.global::<KeyVault>().set_error_text(SharedString::new());
        }
    });
    let w = ui.as_weak();
    kv.on_dismiss_notice(move || {
        if let Some(ui) = w.upgrade() {
            ui.global::<KeyVault>().set_notice(SharedString::new());
        }
    });

    let timer = slint::Timer::default();
    let w = ui.as_weak();
    timer.start(
        slint::TimerMode::Repeated,
        std::time::Duration::from_secs(1),
        move || {
            if let Some(ui) = w.upgrade() {
                tick(&ui);
            }
        },
    );
    with(|s| s.timer = Some(timer));
}

/// For headless screenshots: uses `dir` and `protector` instead of the
/// real vault and DPAPI, unlocked without Windows Hello.
pub fn use_vault_for_snapshot(
    ui: &AppWindow,
    dir: &std::path::Path,
    protector: Box<dyn Protector>,
    secrets: &[(&str, &str, &str)],
) {
    let mut v = Vault::open(dir).expect("open demo vault");
    if v.state() == VState::NotCreated {
        v.create(protector.as_ref(), now())
            .expect("create demo vault");
    } else {
        v.unlock(protector.as_ref(), now())
            .expect("unlock demo vault");
    }
    for (name, service, tags) in secrets {
        let _ = v.add(name, service, &parse_tags(tags), "sk-demo-0000", now());
    }
    let first = v.list().first().map(|m| m.id.clone());
    with(|s| {
        s.vault = Some(v);
        s.protector = protector;
        s.selected = first;
    });
    render(ui);
}

/// For headless screenshots: locks the snapshot vault.
pub fn lock_for_snapshot(ui: &AppWindow) {
    ui.global::<KeyVault>().invoke_lock_now();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_and_lock_text() {
        assert_eq!(parse_tags(" a, ,b ,"), ["a", "b"]);
        assert_eq!(lock_text(Some(598)), "Locks in 9:58");
        assert_eq!(lock_text(None), "");
    }

    #[test]
    fn hello_messages_explain_what_to_do() {
        assert!(
            hello_note(HelloStatus::NotSetUp)
                .0
                .contains("Sign-in options")
        );
        assert!(!hello_note(HelloStatus::NoDevice).1);
        assert!(hello_note(HelloStatus::Available).1);
        assert!(hello_failure(HelloResult::Canceled).contains("stayed locked"));
    }
}
