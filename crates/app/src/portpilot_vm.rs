//! PortPilot view-model. Snapshots are taken on a worker thread; the
//! collector's caches live behind a mutex so refreshes stay cheap. Auto
//! refresh runs only while the page is open and keeps the selection.

use crate::{AppWindow, FavChip, InfoField, InfoLine, Nav, PortPilot, PortRow};
use cooltools_platform::{clipboard, clock, shell};
use cooltools_portpilot::scope::Scope;
use cooltools_portpilot::settings::{FILE_NAME, Settings, parse_port};
use cooltools_portpilot::snapshot::{Access, Binding, Collector, Inspection, Snapshot};
use cooltools_portpilot::{
    Field, KillOutcome, OsSystem, ProcIdentity, Proto, SocketState, actions, probe,
};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub const PAGE: i32 = 5;

const SCOPES: [(&str, Option<Scope>); 5] = [
    ("Any address", None),
    ("This PC only", Some(Scope::Loopback)),
    ("Local network", Some(Scope::Lan)),
    ("All networks", Some(Scope::Wildcard)),
    ("Public address", Some(Scope::Other)),
];

#[derive(Clone, PartialEq, Eq)]
enum ProjectFilter {
    All,
    Named(String),
    None,
}

struct State {
    settings: Settings,
    settings_file: PathBuf,
    collector: Arc<Mutex<Collector>>,
    snap: Option<Arc<Snapshot>>,
    taken_at: u64,
    /// Indexes into `snap.bindings` of the rows shown.
    visible: Vec<usize>,
    selected_key: Option<String>,
    inspection: Option<(u32, Inspection)>,
    search: String,
    proto: i32,
    scope: usize,
    project: ProjectFilter,
    project_names: Vec<String>,
    refreshing: bool,
    pending_check: Option<u16>,
    /// What the danger dialog will end: name and identity as the user saw them.
    target: Option<(String, ProcIdentity, i32)>,
    admin_dismissed: bool,
    elevated: bool,
    timer: Option<slint::Timer>,
}

impl Default for State {
    fn default() -> Self {
        State {
            settings: Settings::default(),
            settings_file: PathBuf::new(),
            collector: Arc::new(Mutex::new(Collector::default())),
            snap: None,
            taken_at: 0,
            visible: Vec::new(),
            selected_key: None,
            inspection: None,
            search: String::new(),
            proto: 1,
            scope: 0,
            project: ProjectFilter::All,
            project_names: Vec::new(),
            refreshing: false,
            pending_check: None,
            target: None,
            admin_dismissed: false,
            elevated: false,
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

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn local_hms(secs: u64) -> String {
    let t = (secs as i64 + clock::utc_offset_seconds()).max(0) as u64;
    let lt = clock::from_unix_utc(t);
    format!("{:02}:{:02}:{:02}", lt.hour, lt.minute, t % 60)
}

fn local_date_time(ms: u64) -> String {
    let t = (ms as i64 / 1000 + clock::utc_offset_seconds()).max(0) as u64;
    let lt = clock::from_unix_utc(t);
    format!("{} {:02}:{:02}", clock::short_date(&lt), lt.hour, lt.minute)
}

fn duration_text(secs: u64) -> String {
    match secs {
        0..=59 => format!("{secs} s"),
        60..=3599 => format!("{} min", secs / 60),
        3600..=86_399 => format!("{} h {} min", secs / 3600, (secs % 3600) / 60),
        _ => {
            let d = secs / 86_400;
            format!(
                "{d} day{} {} h",
                if d == 1 { "" } else { "s" },
                (secs % 86_400) / 3600
            )
        }
    }
}

fn bytes_text(b: u64) -> String {
    const MB: f64 = 1024.0 * 1024.0;
    let mb = b as f64 / MB;
    if mb >= 1024.0 {
        format!("{:.1} GB", mb / 1024.0)
    } else if mb >= 10.0 {
        format!("{mb:.0} MB")
    } else {
        format!("{mb:.1} MB")
    }
}

fn scope_chip(s: Scope) -> (&'static str, i32) {
    match s {
        Scope::Loopback => ("This PC", 1),
        Scope::Lan => ("LAN", 2),
        Scope::Wildcard => ("All networks", 2),
        Scope::Other => ("Public", 3),
    }
}

fn process_name(snap: &Snapshot, b: &Binding) -> String {
    match (b.pid, snap.process(b.pid)) {
        (_, Some(p)) => p.name.clone(),
        (Some(pid), None) => format!("PID {pid}"),
        (None, None) => "Hidden".into(),
    }
}

fn is_visible(s: &State, snap: &Snapshot, b: &Binding) -> bool {
    match s.proto {
        1 if b.proto != Proto::Tcp => return false,
        2 if b.proto != Proto::Udp => return false,
        _ => {}
    }
    if let Some(scope) = SCOPES.get(s.scope).and_then(|x| x.1)
        && b.scope != scope
    {
        return false;
    }
    let info = snap.process(b.pid);
    let project = info
        .and_then(|p| p.project.as_ref())
        .map(|p| p.name.as_str());
    match &s.project {
        ProjectFilter::All => {}
        ProjectFilter::Named(n) if project != Some(n.as_str()) => return false,
        ProjectFilter::None if project.is_some() => return false,
        _ => {}
    }
    let q = s.search.trim().to_lowercase();
    if q.is_empty() {
        return true;
    }
    let mut hay = vec![
        b.local.port().to_string(),
        b.local.ip().to_string(),
        process_name(snap, b).to_lowercase(),
    ];
    if let Some(pid) = b.pid {
        hay.push(pid.to_string());
    }
    if let Some(p) = project {
        hay.push(p.to_lowercase());
    }
    if let Some(d) = &b.docker {
        hay.push(d.label().to_lowercase());
        hay.push(d.image.to_lowercase());
    }
    q.split_whitespace()
        .all(|word| hay.iter().any(|h| h.contains(word)))
}

fn selected_binding(s: &State) -> Option<(Arc<Snapshot>, usize)> {
    let snap = s.snap.clone()?;
    let key = s.selected_key.as_ref()?;
    let i = snap.bindings.iter().position(|b| &b.key() == key)?;
    Some((snap, i))
}

fn selected_pid(s: &State) -> Option<u32> {
    let (snap, i) = selected_binding(s)?;
    snap.bindings[i].pid
}

/// Rebuilds the table, filters, favourites and summary from the snapshot.
fn render(ui: &AppWindow) {
    let pp = ui.global::<PortPilot>();
    with(|s| {
        let Some(snap) = s.snap.clone() else {
            return;
        };
        let mut names: Vec<String> = snap
            .processes
            .values()
            .filter_map(|p| p.project.as_ref().map(|x| x.name.clone()))
            .collect();
        names.sort_by_key(|n| n.to_lowercase());
        names.dedup();
        s.project_names = names;
        if let ProjectFilter::Named(n) = &s.project
            && !s.project_names.contains(n)
        {
            s.project = ProjectFilter::All;
        }

        s.visible = (0..snap.bindings.len())
            .filter(|&i| is_visible(s, &snap, &snap.bindings[i]))
            .collect();
        let rows: Vec<PortRow> = s
            .visible
            .iter()
            .map(|&i| {
                let b = &snap.bindings[i];
                let info = snap.process(b.pid);
                let (scope, tone) = scope_chip(b.scope);
                PortRow {
                    port: b.local.port().to_string().into(),
                    proto: b.proto.as_str().into(),
                    address: b.local.ip().to_string().into(),
                    scope: scope.into(),
                    scope_tone: tone,
                    process: process_name(&snap, b).into(),
                    pid: b.pid.map(|p| p.to_string()).unwrap_or("—".into()).into(),
                    project: info
                        .and_then(|p| p.project.as_ref())
                        .map(|p| p.name.clone())
                        .unwrap_or_default()
                        .into(),
                    docker: b
                        .docker
                        .as_ref()
                        .map(|d| d.label())
                        .unwrap_or_default()
                        .into(),
                    hidden: info.map(|p| p.access == Access::Denied).unwrap_or(true),
                    favorite: s.settings.is_favorite(b.local.port()),
                }
            })
            .collect();
        pp.set_rows(model(rows));
        let sel = s
            .selected_key
            .as_ref()
            .and_then(|k| s.visible.iter().position(|&i| &snap.bindings[i].key() == k));
        pp.set_selected(sel.map(|i| i as i32).unwrap_or(-1));

        pp.set_scope_items(model(
            SCOPES.iter().map(|x| SharedString::from(x.0)).collect(),
        ));
        pp.set_scope_text(SCOPES[s.scope.min(SCOPES.len() - 1)].0.into());
        let mut items: Vec<SharedString> = vec!["All projects".into()];
        items.extend(s.project_names.iter().map(SharedString::from));
        items.push("No project".into());
        pp.set_project_items(model(items));
        pp.set_project_text(
            match &s.project {
                ProjectFilter::All => "All projects".to_string(),
                ProjectFilter::Named(n) => n.clone(),
                ProjectFilter::None => "No project".to_string(),
            }
            .into(),
        );

        let favs: Vec<FavChip> = s
            .settings
            .favorites
            .iter()
            .map(|&port| {
                let users = snap.users_of(port);
                FavChip {
                    port: port.to_string().into(),
                    text: users
                        .first()
                        .map(|b| process_name(&snap, b))
                        .unwrap_or_else(|| "free".into())
                        .into(),
                    used: !users.is_empty(),
                }
            })
            .collect();
        pp.set_favorites(model(favs));

        let total = snap.bindings.len();
        let mut summary = format!(
            "Showing {} of {total} · updated {}",
            s.visible.len(),
            local_hms(s.taken_at)
        );
        let docker = snap.bindings.iter().filter(|b| b.docker.is_some()).count();
        if docker > 0 {
            summary.push_str(&format!(" · {docker} from Docker"));
        }
        pp.set_summary(summary.into());
        pp.set_show_admin_banner(!s.elevated && !s.admin_dismissed && snap.hidden_count() > 0);
    });
    fill_detail(ui);
}

fn field_text<T>(f: &Field<T>, show: impl Fn(&T) -> String) -> (String, i32) {
    match f {
        Field::Ok(v) => (show(v), 0),
        Field::Denied => ("Hidden: needs administrator rights".into(), 1),
        Field::Unavailable => ("Not available".into(), 2),
    }
}

fn fill_detail(ui: &AppWindow) {
    let pp = ui.global::<PortPilot>();
    with(|s| {
        let Some((snap, i)) = selected_binding(s) else {
            pp.set_selected(-1);
            return;
        };
        let b = &snap.bindings[i];
        let info = snap.process(b.pid);
        let name = process_name(&snap, b);
        let port = b.local.port();
        pp.set_d_title(name.clone().into());
        let mut sub = match b.pid {
            Some(pid) => format!("PID {pid} · "),
            None => String::new(),
        };
        let addr = match b.local {
            std::net::SocketAddr::V6(a) => format!("[{}]:{}", a.ip(), a.port()),
            a => a.to_string(),
        };
        sub.push_str(&if b.proto == Proto::Tcp {
            format!("listening on {addr}")
        } else {
            format!("UDP on {addr}")
        });
        let insp = s
            .inspection
            .as_ref()
            .filter(|(pid, _)| Some(*pid) == b.pid)
            .map(|(_, x)| x);
        if let Some(started) = insp.and_then(|x| x.details.started_ms.ok().copied()) {
            let up = (unix_now() * 1000).saturating_sub(started) / 1000;
            sub.push_str(&format!(" · running {}", duration_text(up)));
        }
        pp.set_d_subtitle(sub.into());

        let me = std::process::id();
        let access = match (b.pid, info.map(|p| p.access)) {
            (None, _) => "The program using this port can't be read without administrator rights.",
            (Some(p), _) if p == me => "This is Cool Tools itself.",
            (Some(0 | 4), _) => "This port belongs to Windows itself.",
            (_, Some(Access::Denied)) | (_, None) => {
                "Windows didn't allow reading this process. It may be a system service or belong to another user."
            }
            (_, Some(Access::Partial)) => {
                "Some details are hidden. Run Cool Tools as administrator to see them."
            }
            (_, Some(Access::Full)) => "",
        };
        pp.set_d_access(access.into());

        let mut fields: Vec<InfoField> = Vec::new();
        let mut push = |label: &str, (value, state): (String, i32)| {
            fields.push(InfoField {
                label: label.into(),
                value: value.into(),
                state,
            });
        };
        if let Some(x) = insp {
            let d = &x.details;
            push("Program", field_text(&d.exe, |p| p.display().to_string()));
            push(
                "Command",
                field_text(&d.command_line, |c| {
                    let c: String = c.chars().take(600).collect();
                    c
                }),
            );
            push("Folder", field_text(&d.cwd, |p| p.display().to_string()));
            push("User", field_text(&d.user, |u| u.clone()));
            push(
                "Started",
                field_text(&d.started_ms, |ms| local_date_time(*ms)),
            );
            let cpu = match (&d.cpu_ms, x.cpu_percent) {
                (Field::Ok(ms), Some(p)) => (
                    format!("{p:.1}% now · {} in total", duration_text(ms / 1000)),
                    0,
                ),
                (Field::Ok(ms), None) => (format!("{} in total", duration_text(ms / 1000)), 0),
                (f, _) => field_text(f, |_| String::new()),
            };
            push("CPU", cpu);
            push("Memory", field_text(&d.rss_bytes, |b| bytes_text(*b)));
        } else if b.pid.is_some() {
            push("Details", ("Reading…".into(), 2));
        }
        if let Some(entry) = b
            .pid
            .and_then(|pid| snap.all_processes.iter().find(|p| p.pid == pid))
        {
            push("Threads", (entry.threads.to_string(), 0));
        }
        pp.set_d_fields(model(fields));

        match info.and_then(|p| p.project.as_ref()) {
            Some(p) => {
                pp.set_d_project(p.name.clone().into());
                pp.set_d_project_detail(
                    format!(
                        "{} · found from the {} ({})",
                        p.root.display(),
                        p.evidence.label(),
                        p.marker
                    )
                    .into(),
                );
            }
            None => {
                pp.set_d_project(SharedString::new());
                pp.set_d_project_detail(SharedString::new());
            }
        }
        match &b.docker {
            Some(d) => {
                pp.set_d_docker(d.label().into());
                pp.set_d_docker_detail(
                    format!("{} · {} · {}", d.container, d.image, d.mappings.join(", ")).into(),
                );
            }
            None => {
                pp.set_d_docker(SharedString::new());
                pp.set_d_docker_detail(SharedString::new());
            }
        }

        let children: Vec<InfoLine> = b
            .pid
            .map(|pid| {
                snap.children(pid)
                    .iter()
                    .take(20)
                    .map(|c| InfoLine {
                        text: c.name.clone().into(),
                        detail: format!("PID {}", c.pid).into(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        pp.set_d_children(model(children));
        let conns: Vec<InfoLine> = b
            .pid
            .map(|pid| {
                snap.connections_of(pid)
                    .iter()
                    .take(20)
                    .map(|c| InfoLine {
                        text: match c.remote {
                            Some(r) => format!("{} → {}", c.local, r),
                            None => c.local.to_string(),
                        }
                        .into(),
                        detail: match c.state {
                            SocketState::Established => "Connected",
                            _ => "Opening or closing",
                        }
                        .into(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        pp.set_d_connections(model(conns));

        pp.set_d_has_pid(b.pid.is_some());
        pp.set_d_has_url(b.loopback_url().is_some());
        pp.set_d_has_folder(folder_for(s).is_some());
        let can_end = info.and_then(|p| p.identity.as_ref()).is_some()
            && !matches!(b.pid, Some(0) | Some(4) | None)
            && b.pid != Some(me);
        pp.set_d_can_end(can_end);
        pp.set_d_port(port.to_string().into());
        pp.set_d_favorite(s.settings.is_favorite(port));
    });
}

/// The project root, or the program's folder.
fn folder_for(s: &State) -> Option<PathBuf> {
    let (snap, i) = selected_binding(s)?;
    let b = &snap.bindings[i];
    if let Some(p) = snap.process(b.pid).and_then(|p| p.project.as_ref()) {
        return Some(p.root.clone());
    }
    let (pid, x) = s.inspection.as_ref()?;
    if Some(*pid) != b.pid {
        return None;
    }
    x.details
        .exe
        .ok()
        .and_then(|e| e.parent().map(|p| p.to_path_buf()))
        .filter(|p| p.is_dir())
}

fn reset_detail_state(ui: &AppWindow) {
    let pp = ui.global::<PortPilot>();
    pp.set_probe_text(SharedString::new());
    pp.set_confirm_kind(0);
    with(|s| s.target = None);
}

fn apply_check(ui: &AppWindow, port: u16) {
    let pp = ui.global::<PortPilot>();
    let found = with(|s| {
        let snap = s.snap.clone()?;
        let users = snap.users_of(port);
        let first = users.first()?;
        let text = format!(
            "{} (PID {}) is using it",
            process_name(&snap, first),
            first.pid.map(|p| p.to_string()).unwrap_or("hidden".into())
        );
        let key = first.key();
        // Make sure the row is visible, then select it.
        if !is_visible(s, &snap, first) {
            s.search.clear();
            s.proto = 0;
            s.scope = 0;
            s.project = ProjectFilter::All;
        }
        s.selected_key = Some(key);
        s.inspection = None;
        Some((text, first.pid))
    });
    match found {
        Some((text, pid)) => {
            pp.set_check_answer(text.into());
            pp.set_check_tone(2);
            pp.set_search(with(|s| s.search.clone()).into());
            pp.set_proto_filter(with(|s| s.proto));
            reset_detail_state(ui);
            render(ui);
            if let Some(pid) = pid {
                inspect(ui, pid);
            }
        }
        None => {
            pp.set_check_answer(format!("Port {port} is free").into());
            pp.set_check_tone(1);
        }
    }
}

/// Takes a fresh snapshot on a worker thread.
pub fn refresh(ui: &AppWindow) {
    if with(|s| std::mem::replace(&mut s.refreshing, true)) {
        return;
    }
    let pp = ui.global::<PortPilot>();
    pp.set_refreshing(true);
    let (collector, pid) = with(|s| (s.collector.clone(), selected_pid(s)));
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let mut c = collector.lock().unwrap_or_else(|p| p.into_inner());
        let result = c.collect(&OsSystem);
        let insp = pid.map(|pid| (pid, c.inspect(&OsSystem, pid)));
        let elevated = cooltools_platform::procnet::is_elevated();
        drop(c);
        let _ = weak.upgrade_in_event_loop(move |ui| apply(&ui, result, insp, elevated));
    });
}

fn apply(
    ui: &AppWindow,
    result: cooltools_core::error::Result<Snapshot>,
    insp: Option<(u32, Inspection)>,
    elevated: bool,
) {
    let pp = ui.global::<PortPilot>();
    pp.set_refreshing(false);
    with(|s| s.refreshing = false);
    let snap = match result {
        Ok(s) => s,
        Err(e) => {
            pp.set_error_text(format!("Couldn't read the ports: {}", e.message).into());
            return;
        }
    };
    let selection_gone = with(|s| {
        s.snap = Some(Arc::new(snap));
        s.taken_at = unix_now();
        s.elevated = elevated;
        if insp.is_some() {
            s.inspection = insp;
        }
        let gone = s.selected_key.is_some() && selected_binding(s).is_none();
        // Keep a pending "End process" dialog open: it ends by identity.
        if gone && s.target.is_none() {
            s.selected_key = None;
            s.inspection = None;
        }
        gone
    });
    if selection_gone && with(|s| s.target.is_none()) {
        reset_detail_state(ui);
    }
    render(ui);
    if let Some(port) = with(|s| s.pending_check.take()) {
        apply_check(ui, port);
    }
}

fn inspect(ui: &AppWindow, pid: u32) {
    let collector = with(|s| s.collector.clone());
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let x = collector
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .inspect(&OsSystem, pid);
        let _ = weak.upgrade_in_event_loop(move |ui| {
            let still = with(|s| {
                if selected_pid(s) == Some(pid) {
                    s.inspection = Some((pid, x));
                    true
                } else {
                    false
                }
            });
            if still {
                fill_detail(&ui);
            }
        });
    });
}

fn save_settings(ui: &AppWindow) {
    let r = with(|s| cooltools_core::storage::save_json(&s.settings_file, &s.settings));
    if let Err(e) = r {
        ui.global::<PortPilot>()
            .set_error_text(format!("Couldn't save PortPilot settings: {}", e.message).into());
    }
}

/// Called when the page opens.
pub fn on_show(ui: &AppWindow) {
    refresh(ui);
}

fn end_message(name: &str, pid: u32, outcome: KillOutcome) -> Result<String, String> {
    match outcome {
        KillOutcome::Ended => Ok(format!("Ended {name} (PID {pid}).")),
        KillOutcome::AlreadyExited => Ok(format!("{name} (PID {pid}) had already exited.")),
        KillOutcome::Stale => Err(format!(
            "Nothing was ended: PID {pid} now belongs to a different process. Refresh and check again."
        )),
    }
}

pub fn install(ui: &AppWindow) {
    let file = cooltools_platform::dirs::data_dir().join(FILE_NAME);
    let (settings, notice) = match cooltools_core::storage::load_json::<Settings>(&file) {
        Ok(cooltools_core::storage::Loaded::Recovered { value, backup }) => (
            value,
            format!(
                "PortPilot's settings file was damaged, so defaults are in use. The old file was kept as {}.",
                backup.display()
            ),
        ),
        Ok(l) => (l.into_value(), String::new()),
        Err(e) => (Settings::default(), e.message),
    };
    let settings = settings.normalized();
    let pp = ui.global::<PortPilot>();
    pp.set_auto_refresh(settings.auto_refresh);
    pp.set_error_text(notice.into());
    pp.set_proto_filter(1);
    pp.set_summary("Open this page to read the ports.".into());
    let interval = settings.refresh_seconds;
    with(|s| {
        s.settings = settings;
        s.settings_file = file;
    });

    let w = ui.as_weak();
    pp.on_refresh(move || {
        if let Some(ui) = w.upgrade() {
            refresh(&ui);
        }
    });
    let w = ui.as_weak();
    pp.on_search_edited(move |t| {
        let Some(ui) = w.upgrade() else { return };
        with(|s| s.search = t.to_string());
        render(&ui);
    });
    let w = ui.as_weak();
    pp.on_proto_changed(move |i| {
        let Some(ui) = w.upgrade() else { return };
        with(|s| s.proto = i.clamp(0, 2));
        render(&ui);
    });
    let w = ui.as_weak();
    pp.on_scope_selected(move |i| {
        let Some(ui) = w.upgrade() else { return };
        with(|s| s.scope = (i.max(0) as usize).min(SCOPES.len() - 1));
        render(&ui);
    });
    let w = ui.as_weak();
    pp.on_project_selected(move |i| {
        let Some(ui) = w.upgrade() else { return };
        with(|s| {
            let i = i.max(0) as usize;
            s.project = if i == 0 {
                ProjectFilter::All
            } else if let Some(n) = s.project_names.get(i - 1) {
                ProjectFilter::Named(n.clone())
            } else {
                ProjectFilter::None
            };
        });
        render(&ui);
    });
    let w = ui.as_weak();
    pp.on_auto_toggled(move |on| {
        let Some(ui) = w.upgrade() else { return };
        with(|s| s.settings.auto_refresh = on);
        save_settings(&ui);
    });
    let w = ui.as_weak();
    pp.on_select(move |row| {
        let Some(ui) = w.upgrade() else { return };
        let pid = with(|s| {
            let snap = s.snap.clone()?;
            let &i = s.visible.get(row.max(0) as usize)?;
            let b = &snap.bindings[i];
            let same = s.selected_key.as_deref() == Some(b.key().as_str());
            s.selected_key = Some(b.key());
            if !same {
                s.inspection = None;
            }
            Some((b.pid, same))
        });
        let Some((pid, same)) = pid else { return };
        if !same {
            reset_detail_state(&ui);
        }
        render(&ui);
        if let Some(pid) = pid {
            inspect(&ui, pid);
        }
    });
    let w = ui.as_weak();
    pp.on_close_detail(move || {
        let Some(ui) = w.upgrade() else { return };
        with(|s| {
            s.selected_key = None;
            s.inspection = None;
        });
        reset_detail_state(&ui);
        render(&ui);
    });
    let w = ui.as_weak();
    pp.on_copy_pid(move || {
        let Some(ui) = w.upgrade() else { return };
        if let Some(pid) = with(|s| selected_pid(s)) {
            copy(&ui, &pid.to_string(), &format!("Copied PID {pid}"));
        }
    });
    let w = ui.as_weak();
    pp.on_copy_url(move || {
        let Some(ui) = w.upgrade() else { return };
        let url =
            with(|s| selected_binding(s).and_then(|(snap, i)| snap.bindings[i].loopback_url()));
        if let Some(url) = url {
            copy(&ui, &url, &format!("Copied {url}"));
        }
    });
    let w = ui.as_weak();
    pp.on_open_folder(move || {
        let Some(ui) = w.upgrade() else { return };
        if let Some(dir) = with(|s| folder_for(s))
            && let Err(e) = shell::open_folder(&dir)
        {
            ui.global::<PortPilot>().set_error_text(e.message.into());
        }
    });
    let w = ui.as_weak();
    pp.on_open_browser(move || {
        let Some(ui) = w.upgrade() else { return };
        let url =
            with(|s| selected_binding(s).and_then(|(snap, i)| snap.bindings[i].loopback_url()));
        if let Some(url) = url
            && let Err(e) = shell::open_local_url(&url)
        {
            ui.global::<PortPilot>().set_error_text(e.message.into());
        }
    });
    let w = ui.as_weak();
    pp.on_probe(move || {
        let Some(ui) = w.upgrade() else { return };
        let Some((key, url)) = with(|s| {
            let (snap, i) = selected_binding(s)?;
            Some((snap.bindings[i].key(), snap.bindings[i].loopback_url()?))
        }) else {
            return;
        };
        let pp = ui.global::<PortPilot>();
        pp.set_probing(true);
        pp.set_probe_text(format!("Asking {url}…").into());
        let weak = ui.as_weak();
        std::thread::spawn(move || {
            let text = match probe::probe(&url) {
                Ok(r) => r.summary(),
                Err(e) => e.message,
            };
            let _ = weak.upgrade_in_event_loop(move |ui| {
                let pp = ui.global::<PortPilot>();
                pp.set_probing(false);
                if with(|s| s.selected_key.as_deref() == Some(key.as_str())) {
                    pp.set_probe_text(text.into());
                }
            });
        });
    });
    let w = ui.as_weak();
    pp.on_toggle_favorite(move || {
        let Some(ui) = w.upgrade() else { return };
        let changed = with(|s| {
            let (snap, i) = selected_binding(s)?;
            Some(s.settings.toggle_favorite(snap.bindings[i].local.port()))
        });
        if changed.is_some() {
            save_settings(&ui);
            render(&ui);
        }
    });
    let w = ui.as_weak();
    pp.on_ask_end(move |kind| {
        let Some(ui) = w.upgrade() else { return };
        let pp = ui.global::<PortPilot>();
        let dialog = with(|s| {
            let (snap, i) = selected_binding(s)?;
            let b = &snap.bindings[i];
            let info = snap.process(b.pid)?;
            let id = info.identity.clone()?;
            let name = info.name.clone();
            let pid = id.pid;
            if pid == std::process::id() || pid == 0 || pid == 4 {
                return None;
            }
            let port = b.local.port();
            let (title, body) = if kind == 1 {
                let kids = snap.children(pid).len();
                let mut body = format!(
                    "It stops immediately, without a chance to save its work. Port {port} is freed unless something else holds it."
                );
                if kids > 0 {
                    body.push_str(&format!(
                        " Its {kids} child process{} keep running.",
                        if kids == 1 { "" } else { "es" }
                    ));
                }
                (format!("End {name} (PID {pid})?"), body)
            } else {
                let all = snap.descendants(pid);
                let body = if all.is_empty() {
                    format!("It has no child processes, so only {name} ends. It stops immediately, without a chance to save its work.")
                } else {
                    let shown: Vec<String> = all
                        .iter()
                        .take(6)
                        .map(|p| format!("{} (PID {})", p.name, p.pid))
                        .collect();
                    let more = all.len().saturating_sub(6);
                    format!(
                        "These also stop immediately, without a chance to save: {}{}.",
                        shown.join(", "),
                        if more > 0 { format!(", and {more} more") } else { String::new() }
                    )
                };
                (format!("End {name} (PID {pid}) and everything it started?"), body)
            };
            s.target = Some((name, id, kind));
            Some((title, body))
        });
        if let Some((title, body)) = dialog {
            pp.set_confirm_title(title.into());
            pp.set_confirm_body(body.into());
            pp.set_confirm_kind(kind.clamp(1, 2));
        }
    });
    let w = ui.as_weak();
    pp.on_cancel_end(move || {
        let Some(ui) = w.upgrade() else { return };
        reset_detail_state(&ui);
        render(&ui);
    });
    let w = ui.as_weak();
    pp.on_confirm_end(move || {
        let Some(ui) = w.upgrade() else { return };
        let Some((name, id, kind)) = with(|s| s.target.clone()) else {
            return;
        };
        let pp = ui.global::<PortPilot>();
        pp.set_ending(true);
        let weak = ui.as_weak();
        std::thread::spawn(move || {
            let msg = if kind == 1 {
                match actions::end_process(&OsSystem, &id) {
                    Ok(o) => end_message(&name, id.pid, o),
                    Err(e) => Err(e.message),
                }
            } else {
                match actions::end_tree(&OsSystem, &id) {
                    Ok(r) if r.root == Some(KillOutcome::Stale) || !r.failed.is_empty() => {
                        Err(r.summary(&name, id.pid))
                    }
                    Ok(r) => Ok(r.summary(&name, id.pid)),
                    Err(e) => Err(e.message),
                }
            };
            let _ = weak.upgrade_in_event_loop(move |ui| {
                let pp = ui.global::<PortPilot>();
                pp.set_ending(false);
                match msg {
                    Ok(m) => {
                        pp.set_notice(m.clone().into());
                        pp.set_error_text(SharedString::new());
                        ui.global::<Nav>().set_status(m.into());
                    }
                    Err(m) => pp.set_error_text(m.into()),
                }
                reset_detail_state(&ui);
                refresh(&ui);
            });
        });
    });
    let w = ui.as_weak();
    pp.on_check(move || {
        let Some(ui) = w.upgrade() else { return };
        let pp = ui.global::<PortPilot>();
        match parse_port(&pp.get_check_text()) {
            Some(port) => {
                pp.set_check_answer(SharedString::new());
                let busy = with(|s| {
                    s.pending_check = Some(port);
                    s.refreshing
                });
                if !busy {
                    refresh(&ui);
                }
            }
            None => {
                pp.set_check_answer("Type a port from 1 to 65535".into());
                pp.set_check_tone(2);
            }
        }
    });
    let w = ui.as_weak();
    pp.on_favorite_clicked(move |i| {
        let Some(ui) = w.upgrade() else { return };
        let port = with(|s| s.settings.favorites.get(i.max(0) as usize).copied());
        if let Some(port) = port {
            let pp = ui.global::<PortPilot>();
            pp.set_check_text(port.to_string().into());
            pp.invoke_check();
        }
    });
    let w = ui.as_weak();
    pp.on_dismiss_error(move || {
        if let Some(ui) = w.upgrade() {
            ui.global::<PortPilot>().set_error_text(SharedString::new());
        }
    });
    let w = ui.as_weak();
    pp.on_dismiss_notice(move || {
        if let Some(ui) = w.upgrade() {
            ui.global::<PortPilot>().set_notice(SharedString::new());
        }
    });
    let w = ui.as_weak();
    pp.on_dismiss_admin(move || {
        let Some(ui) = w.upgrade() else { return };
        with(|s| s.admin_dismissed = true);
        ui.global::<PortPilot>().set_show_admin_banner(false);
    });

    // Auto refresh while the page is open and no dialog is up.
    let timer = slint::Timer::default();
    let w = ui.as_weak();
    timer.start(
        slint::TimerMode::Repeated,
        std::time::Duration::from_secs(u64::from(interval)),
        move || {
            let Some(ui) = w.upgrade() else { return };
            let open = ui.global::<Nav>().get_page() == PAGE;
            let go = with(|s| s.settings.auto_refresh && !s.refreshing && s.target.is_none());
            if open && go {
                refresh(&ui);
            }
        },
    );
    with(|s| s.timer = Some(timer));
}

fn copy(ui: &AppWindow, text: &str, done: &str) {
    match clipboard::set_text(text) {
        Ok(()) => ui.global::<Nav>().set_status(done.into()),
        Err(e) => ui.global::<PortPilot>().set_error_text(e.message.into()),
    }
}

/// For headless screenshots: takes a snapshot on this thread and selects
/// the first row whose port is `select_port`.
pub fn refresh_for_snapshot(ui: &AppWindow, select_port: Option<u16>) {
    let collector = with(|s| s.collector.clone());
    let (result, elevated) = {
        let mut c = collector.lock().unwrap_or_else(|p| p.into_inner());
        (c.collect(&OsSystem), false)
    };
    with(|s| s.refreshing = true);
    apply(ui, result, None, elevated);
    if let Some(port) = select_port {
        let row = with(|s| {
            let snap = s.snap.clone()?;
            s.visible
                .iter()
                .position(|&i| snap.bindings[i].local.port() == port)
        });
        if let Some(row) = row {
            ui.global::<PortPilot>().invoke_select(row as i32);
            let pid = with(|s| selected_pid(s));
            if let Some(pid) = pid {
                let x = collector
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .inspect(&OsSystem, pid);
                with(|s| s.inspection = Some((pid, x)));
                fill_detail(ui);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_values() {
        assert_eq!(duration_text(5), "5 s");
        assert_eq!(duration_text(125), "2 min");
        assert_eq!(duration_text(7_500), "2 h 5 min");
        assert_eq!(duration_text(90_000), "1 day 1 h");
        assert_eq!(bytes_text(5 * 1024 * 1024 / 2), "2.5 MB");
        assert_eq!(bytes_text(300 * 1024 * 1024), "300 MB");
        assert_eq!(bytes_text(3 * 1024 * 1024 * 1024), "3.0 GB");
    }

    #[test]
    fn end_messages_name_the_target() {
        assert_eq!(
            end_message("node.exe", 42, KillOutcome::Ended),
            Ok("Ended node.exe (PID 42).".to_string())
        );
        assert!(end_message("node.exe", 42, KillOutcome::Stale).is_err());
    }
}
