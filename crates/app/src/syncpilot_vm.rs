//! SyncPilot view-model. Updates run one at a time on a worker thread from
//! a queue; a 60-second timer on the UI thread queues scheduled runs,
//! including runs missed while the app was closed (FR-SP-007).

use crate::{AppWindow, CommandRow, FoundRepo, RepoRow, RunRow, StepRow, SyncPilot};
use cooltools_platform::{clock, dialogs, shell};
use cooltools_syncpilot::model::{Fix, MAX_RUNS};
use cooltools_syncpilot::update::unix_now;
use cooltools_syncpilot::{
    Command, Repo, Run, RunStatus, Schedule, StepStatus, discover, schedule, store, update,
};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

pub const PAGE: i32 = 7;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};

#[derive(Default)]
struct State {
    file: PathBuf,
    repos: Vec<Repo>,
    /// The selected repository's id.
    selected: Option<String>,
    run_index: Option<usize>,
    step_index: Option<usize>,
    queue: VecDeque<(String, &'static str)>,
    running: Option<String>,
    found: Vec<(Repo, bool, bool)>,
    discover_root: Option<PathBuf>,
    discover_generation: u64,
    timer: Option<slint::Timer>,
    /// Results of scheduled runs since the queue was last empty: (repo id,
    /// outcome); `None` means the update could not run at all.
    batch: Vec<(String, Option<RunStatus>)>,
    /// The repository to show when the last batch notice is clicked.
    notice_target: Option<String>,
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

/// "just now", "5 min ago", "3 h ago", "2 days ago".
fn ago(then: i64, now: i64) -> String {
    let d = (now - then).max(0);
    match d {
        0..=59 => "just now".into(),
        60..=3599 => format!("{} min ago", d / 60),
        3600..=86_399 => format!("{} h ago", d / 3600),
        _ => {
            let days = d / 86_400;
            format!("{days} day{} ago", if days == 1 { "" } else { "s" })
        }
    }
}

/// "today 08:30", "tomorrow 08:30" or "Mon 21 Dec 08:30" in local time.
fn when_local(t: i64, now: i64, offset: i64) -> String {
    let lt = clock::from_unix_utc((t + offset).max(0) as u64);
    let day = |x: i64| (x + offset).div_euclid(86_400);
    let hm = format!("{:02}:{:02}", lt.hour, lt.minute);
    match day(t) - day(now) {
        0 => format!("today {hm}"),
        1 => format!("tomorrow {hm}"),
        _ => format!("{} {hm}", clock::short_date(&lt)),
    }
}

fn tone(status: RunStatus) -> i32 {
    match status {
        RunStatus::Updated | RunStatus::UpToDate => 1,
        RunStatus::Skipped => 2,
        RunStatus::Failed => 3,
    }
}

fn fix_text(fix: Fix) -> &'static str {
    match fix {
        Fix::None => "",
        Fix::OpenFolder => "Open folder",
        Fix::OpenTerminal | Fix::SignIn => "Open terminal",
        Fix::Retry => "Retry",
    }
}

fn step_label(s: StepStatus) -> (&'static str, i32) {
    match s {
        StepStatus::Ok => ("Done", 1),
        StepStatus::Failed => ("Failed", 3),
        StepStatus::TimedOut => ("Timed out", 3),
        StepStatus::Skipped => ("Skipped", 0),
    }
}

fn is_busy(s: &State, id: &str) -> bool {
    s.running.as_deref() == Some(id) || s.queue.iter().any(|(q, _)| q == id)
}

fn summary(repos: &[Repo]) -> String {
    let (mut up, mut updated, mut attention, mut paused, mut new) = (0, 0, 0, 0, 0);
    for r in repos {
        if !r.enabled {
            paused += 1;
            continue;
        }
        match r.last_run().map(|x| x.status) {
            Some(RunStatus::UpToDate) => up += 1,
            Some(RunStatus::Updated) => updated += 1,
            Some(_) => attention += 1,
            None => new += 1,
        }
    }
    let parts: Vec<String> = [
        (up, "up to date"),
        (updated, "updated"),
        (attention, "need attention"),
        (paused, "paused"),
        (new, "not updated yet"),
    ]
    .iter()
    .filter(|(n, _)| *n > 0)
    .map(|(n, label)| {
        if *n == 1 && *label == "need attention" {
            "1 needs attention".to_string()
        } else {
            format!("{n} {label}")
        }
    })
    .collect();
    let total = repos.len();
    let head = format!("{total} repositor{}", if total == 1 { "y" } else { "ies" });
    if parts.is_empty() {
        head
    } else {
        format!("{head} · {}", parts.join(" · "))
    }
}

fn next_run_text(repos: &[Repo], now: i64, offset: i64) -> String {
    let next = repos
        .iter()
        .filter(|r| r.enabled)
        .filter_map(|r| {
            schedule::next_run(&r.schedule, r.schedule_since, r.last_scheduled, now, offset)
        })
        .min();
    match next {
        Some(t) if t <= now => "Next run: now".into(),
        Some(t) => format!("Next run: {}", when_local(t, now, offset)),
        None => "No updates scheduled".into(),
    }
}

/// Pushes the whole state to the UI.
fn refresh(ui: &AppWindow) {
    let now = unix_now();
    let offset = clock::utc_offset_seconds();
    let sp = ui.global::<SyncPilot>();
    with(|s| {
        let rows: Vec<RepoRow> = s
            .repos
            .iter()
            .map(|r| {
                let last = r.last_run();
                RepoRow {
                    name: r.name.clone().into(),
                    branch: r
                        .branch
                        .clone()
                        .unwrap_or_else(|| "current branch".into())
                        .into(),
                    status: if !r.enabled {
                        "Paused".into()
                    } else {
                        match last {
                            Some(run) => run.message.clone().into(),
                            None => "Not updated yet".into(),
                        }
                    },
                    tone: last.map(|x| tone(x.status)).unwrap_or(0),
                    when: last
                        .map(|x| ago(x.finished, now))
                        .unwrap_or_default()
                        .into(),
                    fix_text: if r.enabled {
                        last.map(|x| fix_text(x.fix)).unwrap_or("")
                    } else {
                        ""
                    }
                    .into(),
                    paused: !r.enabled,
                    busy: is_busy(s, &r.id),
                }
            })
            .collect();
        sp.set_has_repos(!s.repos.is_empty());
        sp.set_summary(summary(&s.repos).into());
        sp.set_next_run(next_run_text(&s.repos, now, offset).into());
        sp.set_any_busy(s.running.is_some());
        sp.set_repos(model(rows));

        let found: Vec<FoundRepo> = s
            .found
            .iter()
            .map(|(r, checked, followed)| {
                let branch = r.branch.clone().unwrap_or_else(|| "no branch".into());
                let n = r.commands.len();
                FoundRepo {
                    name: r.name.clone().into(),
                    path: r.root.clone().into(),
                    detail: format!(
                        "{branch} · {n} suggested command{}",
                        if n == 1 { "" } else { "s" }
                    )
                    .into(),
                    checked: *checked,
                    followed: *followed,
                }
            })
            .collect();
        sp.set_found(model(found));

        let idx = s
            .selected
            .as_ref()
            .and_then(|id| s.repos.iter().position(|r| &r.id == id));
        sp.set_selected(idx.map(|i| i as i32).unwrap_or(-1));
        let Some(r) = idx.map(|i| &s.repos[i]) else {
            return;
        };
        sp.set_d_name(r.name.clone().into());
        sp.set_d_path(r.root.clone().into());
        sp.set_d_tracking(
            format!(
                "Follows {}/{}",
                r.remote,
                r.branch
                    .clone()
                    .unwrap_or_else(|| "the checked-out branch".into())
            )
            .into(),
        );
        sp.set_d_paused(!r.enabled);
        sp.set_d_busy(is_busy(s, &r.id));
        sp.set_schedule_hint(
            if !r.enabled {
                "Paused: scheduled updates are off until you resume.".to_string()
            } else {
                match schedule::next_run(
                    &r.schedule,
                    r.schedule_since,
                    r.last_scheduled,
                    now,
                    offset,
                ) {
                    Some(t) if t <= now => "Due now.".into(),
                    Some(t) => format!("Next update {}.", when_local(t, now, offset)),
                    None => "Updates only run when you choose Update.".into(),
                }
            }
            .into(),
        );
        sp.set_commands(model(
            r.commands
                .iter()
                .map(|c| CommandRow {
                    label: c.label.clone().into(),
                    line: c.line.clone().into(),
                    cwd: c.cwd.clone().into(),
                    enabled: c.enabled,
                })
                .collect(),
        ));
        // Newest first.
        let runs: Vec<&Run> = r.runs.iter().rev().collect();
        sp.set_runs(model(
            runs.iter()
                .map(|run| RunRow {
                    when: ago(run.finished, now).into(),
                    status: run.message.clone().into(),
                    tone: tone(run.status),
                    trigger: if run.trigger == "schedule" {
                        "Scheduled"
                    } else {
                        "Manual"
                    }
                    .into(),
                })
                .collect(),
        ));
        let run = s.run_index.and_then(|i| runs.get(i));
        sp.set_run_index(run.map(|_| s.run_index.unwrap_or(0) as i32).unwrap_or(-1));
        let Some(run) = run else {
            sp.set_steps(model(vec![]));
            sp.set_log_lines(model(vec![]));
            return;
        };
        sp.set_run_message(run.message.clone().into());
        sp.set_run_commits(
            if run.commits.is_empty() {
                String::new()
            } else {
                format!("Pulled in: {}", run.commits.join(" · "))
            }
            .into(),
        );
        sp.set_steps(model(
            run.steps
                .iter()
                .map(|st| {
                    let (label, tone) = step_label(st.status);
                    StepRow {
                        name: st.name.clone().into(),
                        status: label.into(),
                        tone,
                        seconds: format!("{:.1} s", st.seconds).into(),
                    }
                })
                .collect(),
        ));
        let step = s.step_index.and_then(|j| run.steps.get(j));
        sp.set_step_index(step.map(|_| s.step_index.unwrap_or(0) as i32).unwrap_or(-1));
        let lines: Vec<SharedString> = step
            .map(|st| {
                st.output
                    .iter()
                    .map(|l| SharedString::from(l.as_str()))
                    .collect()
            })
            .unwrap_or_default();
        sp.set_log_lines(model(lines));
    });
}

fn save(ui: &AppWindow) {
    let r = with(|s| store::save(&s.file, &s.repos));
    if let Err(e) = r {
        ui.global::<SyncPilot>()
            .set_error_text(format!("Couldn't save the repository list: {}", e.message).into());
    }
}

fn selected_repo() -> Option<Repo> {
    with(|s| {
        s.selected
            .as_ref()
            .and_then(|id| s.repos.iter().find(|r| &r.id == id).cloned())
    })
}

fn edit_selected(ui: &AppWindow, f: impl FnOnce(&mut Repo)) {
    let changed = with(|s| {
        let id = s.selected.clone()?;
        let r = s.repos.iter_mut().find(|r| r.id == id)?;
        f(r);
        Some(())
    });
    if changed.is_some() {
        save(ui);
        refresh(ui);
    }
}

/// Queues an update. Returns false when the repository is already queued.
fn enqueue(ui: &AppWindow, id: &str, trigger: &'static str) -> bool {
    let added = with(|s| {
        if is_busy(s, id) {
            return false;
        }
        s.queue.push_back((id.to_string(), trigger));
        true
    });
    pump(ui);
    added
}

/// Starts the next queued update when nothing is running.
fn pump(ui: &AppWindow) {
    let next = with(|s| {
        if s.running.is_some() {
            return None;
        }
        while let Some((id, trigger)) = s.queue.pop_front() {
            if let Some(r) = s.repos.iter().find(|r| r.id == id) {
                s.running = Some(id);
                return Some((r.clone(), trigger));
            }
        }
        None
    });
    refresh(ui);
    let Some((repo, trigger)) = next else {
        let finished = with(|s| {
            (s.running.is_none() && s.queue.is_empty()).then(|| std::mem::take(&mut s.batch))
        });
        if let Some(batch) = finished.filter(|b| !b.is_empty()) {
            let (title, body) = batch_notice(&batch);
            let attention = batch
                .iter()
                .find(|(_, o)| matches!(o, None | Some(RunStatus::Skipped | RunStatus::Failed)))
                .map(|(id, _)| id.clone());
            with(|s| s.notice_target = attention);
            crate::desktop_shell::notify(
                &title,
                &body,
                crate::desktop_shell::NoticeTarget::SyncPilot,
            );
        }
        return;
    };
    ui.global::<crate::Nav>()
        .set_status(format!("SyncPilot: updating {}…", repo.name).into());
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let result = update::update(&repo, trigger);
        let _ = weak.upgrade_in_event_loop(move |ui| {
            let id = repo.id.clone();
            with(|s| {
                s.running = None;
                if trigger == "schedule" {
                    let outcome = result.as_ref().ok().map(|run| run.status);
                    s.batch.push((id.clone(), outcome));
                }
                if let (Ok(run), Some(r)) = (result, s.repos.iter_mut().find(|r| r.id == id)) {
                    r.push_run(run);
                    if s.selected.as_deref() == Some(id.as_str()) {
                        s.run_index = Some(0);
                        s.step_index = None;
                    }
                }
            });
            save(&ui);
            ui.global::<crate::Nav>().set_status("Ready".into());
            pump(&ui);
        });
    });
}

/// The tray notice for a finished batch of scheduled updates (FR-SP-009),
/// for example "4 updated, 1 needs attention".
fn batch_notice(batch: &[(String, Option<RunStatus>)]) -> (String, String) {
    let count =
        |want: fn(&Option<RunStatus>) -> bool| batch.iter().filter(|(_, o)| want(o)).count();
    let updated = count(|o| matches!(o, Some(RunStatus::Updated)));
    let current = count(|o| matches!(o, Some(RunStatus::UpToDate)));
    let attention = batch.len() - updated - current;
    let mut parts = Vec::new();
    if updated > 0 {
        parts.push(format!("{updated} updated"));
    }
    if current > 0 {
        parts.push(format!("{current} already up to date"));
    }
    if attention > 0 {
        parts.push(format!(
            "{attention} need{} attention",
            if attention == 1 { "s" } else { "" }
        ));
    }
    let title = if attention > 0 {
        "SyncPilot: a repository needs attention".to_string()
    } else {
        "SyncPilot: scheduled updates finished".to_string()
    };
    (title, parts.join(", "))
}

/// Whether any enabled repository has a schedule, so closing the window
/// should offer to keep running in the tray.
pub fn has_active_schedule() -> bool {
    with(|s| {
        s.repos
            .iter()
            .any(|r| r.enabled && r.schedule != Schedule::Off)
    })
}

/// Queues every enabled repository (the tray's "Update all repositories").
pub fn update_all(ui: &AppWindow) {
    ui.global::<SyncPilot>().invoke_update_all();
}

/// Shows the repository named by the last batch notice, if any.
pub fn open_notice_target(ui: &AppWindow) {
    if let Some(i) = with(|s| {
        let id = s.notice_target.take()?;
        s.repos.iter().position(|r| r.id == id)
    }) {
        ui.global::<SyncPilot>().invoke_select(i as i32);
    }
}

/// Queues every enabled repository that is due (FR-SP-007).
fn check_schedule(ui: &AppWindow) {
    let now = unix_now();
    let offset = clock::utc_offset_seconds();
    let due: Vec<String> = with(|s| {
        let busy: Vec<String> = s
            .repos
            .iter()
            .filter(|r| is_busy(s, &r.id))
            .map(|r| r.id.clone())
            .collect();
        s.repos
            .iter_mut()
            .filter(|r| r.enabled && !busy.contains(&r.id))
            .filter(|r| {
                schedule::is_due(&r.schedule, r.schedule_since, r.last_scheduled, now, offset)
            })
            .map(|r| {
                r.last_scheduled = Some(now);
                r.id.clone()
            })
            .collect()
    });
    if !due.is_empty() {
        save(ui);
        for id in due {
            enqueue(ui, &id, "schedule");
        }
    } else {
        refresh(ui);
    }
}

fn parse_time(s: &str) -> Option<(u8, u8)> {
    let (h, m) = s.trim().split_once(':')?;
    let (h, m) = (h.trim().parse::<u8>().ok()?, m.trim().parse::<u8>().ok()?);
    (h < 24 && m < 60).then_some((h, m))
}

fn schedule_from_ui(sp: &SyncPilot) -> Option<Schedule> {
    match sp.get_schedule_mode() {
        0 => Some(Schedule::Off),
        1 => parse_time(&sp.get_schedule_time())
            .map(|(hour, minute)| Schedule::Daily { hour, minute }),
        _ => sp
            .get_every_hours()
            .trim()
            .parse::<u8>()
            .ok()
            .filter(|h| (1..=168).contains(h))
            .map(|hours| Schedule::EveryNHours { hours }),
    }
}

fn show_schedule(sp: &SyncPilot, sched: &Schedule) {
    match *sched {
        Schedule::Off => sp.set_schedule_mode(0),
        Schedule::Daily { hour, minute } => {
            sp.set_schedule_mode(1);
            sp.set_schedule_time(format!("{hour:02}:{minute:02}").into());
        }
        Schedule::EveryNHours { hours } => {
            sp.set_schedule_mode(2);
            sp.set_every_hours(hours.to_string().into());
        }
    }
}

fn apply_schedule(ui: &AppWindow) {
    let sp = ui.global::<SyncPilot>();
    match schedule_from_ui(&sp) {
        Some(sched) => edit_selected(ui, |r| {
            if r.schedule != sched {
                r.schedule = sched;
                r.schedule_since = Some(unix_now());
            }
        }),
        None => sp.set_schedule_hint(
            if sp.get_schedule_mode() == 1 {
                "Type a 24-hour time such as 08:30."
            } else {
                "Type a number of hours from 1 to 168."
            }
            .into(),
        ),
    }
}

fn discover_in(ui: &AppWindow, folder: PathBuf) {
    let generation = with(|s| {
        s.discover_generation += 1;
        s.discover_root = Some(folder.clone());
        s.found.clear();
        s.discover_generation
    });
    let sp = ui.global::<SyncPilot>();
    sp.set_discover_folder(folder.display().to_string().into());
    sp.set_discover_busy(true);
    sp.set_discover_text(SharedString::new());
    refresh(ui);
    let followed: Vec<(String, String)> = with(|s| {
        s.repos
            .iter()
            .map(|r| (r.id.clone(), r.root.clone()))
            .collect()
    });
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let roots = discover::find_repos(&folder);
        let mut ids: Vec<String> = followed.iter().map(|(id, _)| id.clone()).collect();
        let found: Vec<(Repo, bool, bool)> = roots
            .iter()
            .map(|root| {
                let already = followed.iter().any(|(_, r)| Path::new(r) == root.as_path());
                let repo = discover::suggest_repo(root, &ids);
                ids.push(repo.id.clone());
                (repo, !already, already)
            })
            .collect();
        let _ = weak.upgrade_in_event_loop(move |ui| {
            if with(|s| s.discover_generation) != generation {
                return;
            }
            let sp = ui.global::<SyncPilot>();
            sp.set_discover_busy(false);
            let n = found.len();
            sp.set_discover_text(
                match n {
                    0 => "No Git repositories were found in that folder (up to 4 levels deep)."
                        .to_string(),
                    1 => "Found 1 repository. Pick the ones to follow.".to_string(),
                    _ => format!("Found {n} repositories. Pick the ones to follow."),
                }
                .into(),
            );
            with(|s| s.found = found);
            refresh(&ui);
        });
    });
}

fn add_repos(ui: &AppWindow, new: Vec<Repo>) -> usize {
    let now = unix_now();
    let added = with(|s| {
        let mut added = 0;
        for mut r in new {
            if s.repos.iter().any(|x| x.root == r.root) {
                continue;
            }
            let ids: Vec<String> = s.repos.iter().map(|x| x.id.clone()).collect();
            r.id = discover::unique_id(&r.id, &ids);
            r.schedule_since = Some(now);
            s.repos.push(r);
            added += 1;
        }
        s.repos.sort_by_key(|r| r.name.to_lowercase());
        added
    });
    save(ui);
    added
}

pub fn install(ui: &AppWindow) {
    let file = store::store_file(&cooltools_platform::dirs::data_dir());
    let (repos, backup) = match store::load(&file) {
        Ok(x) => x,
        Err(e) => {
            ui.global::<SyncPilot>()
                .set_error_text(format!("Couldn't read the repository list: {}", e.message).into());
            (vec![], None)
        }
    };
    if let Some(b) = backup {
        ui.global::<SyncPilot>().set_error_text(
            format!(
                "The repository list was damaged, so it was reset. The old file was kept as {}.",
                b.display()
            )
            .into(),
        );
    }
    with(|s| {
        s.file = file;
        s.repos = repos;
    });
    let sp = ui.global::<SyncPilot>();
    let w = ui.as_weak();
    macro_rules! on {
        ($setter:ident, |$ui:ident $(, $arg:ident)*| $body:block) => {{
            let w = w.clone();
            sp.$setter(move |$($arg),*| {
                let Some($ui) = w.upgrade() else { return };
                $body
            });
        }};
    }

    on!(on_update_all, |ui| {
        let ids: Vec<String> = with(|s| {
            s.repos
                .iter()
                .filter(|r| r.enabled)
                .map(|r| r.id.clone())
                .collect()
        });
        for id in ids {
            enqueue(&ui, &id, "manual");
        }
    });
    on!(on_update, |ui, i| {
        if let Some(id) = with(|s| s.repos.get(i as usize).map(|r| r.id.clone())) {
            enqueue(&ui, &id, "manual");
        }
    });
    on!(on_fix, |ui, i| {
        let Some(r) = with(|s| s.repos.get(i as usize).cloned()) else {
            return;
        };
        let root = PathBuf::from(&r.root);
        let res = match r.last_run().map(|x| x.fix).unwrap_or(Fix::None) {
            Fix::OpenFolder => shell::open_folder(&root),
            Fix::OpenTerminal | Fix::SignIn => shell::open_terminal(&root),
            Fix::Retry => {
                enqueue(&ui, &r.id, "manual");
                Ok(())
            }
            Fix::None => Ok(()),
        };
        if let Err(e) = res {
            ui.global::<SyncPilot>().set_error_text(e.message.into());
        }
    });
    on!(on_select, |ui, i| {
        let repo = with(|s| {
            let r = s.repos.get(i as usize).cloned()?;
            s.selected = Some(r.id.clone());
            s.run_index = if r.runs.is_empty() { None } else { Some(0) };
            s.step_index = None;
            Some(r)
        });
        if let Some(r) = repo {
            let sp = ui.global::<SyncPilot>();
            sp.set_confirm_remove(false);
            show_schedule(&sp, &r.schedule);
        }
        refresh(&ui);
    });
    on!(on_open_folder, |ui| {
        if let Some(r) = selected_repo()
            && let Err(e) = shell::open_folder(Path::new(&r.root))
        {
            ui.global::<SyncPilot>().set_error_text(e.message.into());
        }
    });
    on!(on_open_terminal, |ui| {
        if let Some(r) = selected_repo()
            && let Err(e) = shell::open_terminal(Path::new(&r.root))
        {
            ui.global::<SyncPilot>().set_error_text(e.message.into());
        }
    });
    on!(on_toggle_pause, |ui| {
        edit_selected(&ui, |r| {
            r.enabled = !r.enabled;
            // Resuming doesn't replay slots missed while paused.
            r.schedule_since = Some(unix_now());
        });
    });
    on!(on_ask_remove, |ui| {
        ui.global::<SyncPilot>().set_confirm_remove(true);
    });
    on!(on_cancel_remove, |ui| {
        ui.global::<SyncPilot>().set_confirm_remove(false);
    });
    on!(on_remove, |ui| {
        let name = with(|s| {
            let id = s.selected.take()?;
            if is_busy(s, &id) {
                s.selected = Some(id);
                return None;
            }
            let pos = s.repos.iter().position(|r| r.id == id)?;
            Some(s.repos.remove(pos).name)
        });
        let sp = ui.global::<SyncPilot>();
        sp.set_confirm_remove(false);
        if let Some(name) = name {
            sp.set_notice(format!("Stopped following {name}. Its folder wasn't touched.").into());
            save(&ui);
        }
        refresh(&ui);
    });
    on!(on_schedule_mode_changed, |ui, _m| {
        apply_schedule(&ui);
    });
    on!(on_schedule_edited, |ui| {
        apply_schedule(&ui);
    });
    on!(on_toggle_command, |ui, i, on| {
        edit_selected(&ui, |r| {
            if let Some(c) = r.commands.get_mut(i as usize) {
                c.enabled = on;
            }
        });
    });
    on!(on_move_command, |ui, i, delta| {
        edit_selected(&ui, |r| {
            let i = i as usize;
            let j = i as i64 + i64::from(delta);
            if i < r.commands.len() && j >= 0 && (j as usize) < r.commands.len() {
                r.commands.swap(i, j as usize);
            }
        });
    });
    on!(on_remove_command, |ui, i| {
        edit_selected(&ui, |r| {
            if (i as usize) < r.commands.len() {
                r.commands.remove(i as usize);
            }
        });
    });
    on!(on_add_command, |ui| {
        let sp = ui.global::<SyncPilot>();
        let line = sp.get_new_line().trim().to_string();
        if line.is_empty() || line.contains(['\n', '\r']) {
            return;
        }
        let cwd = match sp.get_new_cwd().trim() {
            "" => ".".to_string(),
            c => c.to_string(),
        };
        if let Some(r) = selected_repo()
            && let Err(e) =
                cooltools_core::paths::contained_join(Path::new(&r.root), Path::new(&cwd))
        {
            sp.set_error_text(e.message.into());
            return;
        }
        let label = match sp.get_new_label().trim() {
            "" => line
                .split_whitespace()
                .take(2)
                .collect::<Vec<_>>()
                .join(" "),
            l => l.to_string(),
        };
        edit_selected(&ui, |r| {
            r.commands.push(Command {
                label,
                line,
                cwd,
                enabled: true,
                timeout_s: 900,
            });
        });
        sp.set_new_label(SharedString::new());
        sp.set_new_line(SharedString::new());
        sp.set_new_cwd(".".into());
    });
    on!(on_select_run, |ui, i| {
        with(|s| {
            s.run_index = Some(i.clamp(0, MAX_RUNS as i32) as usize);
            s.step_index = None;
        });
        refresh(&ui);
    });
    on!(on_select_step, |ui, j| {
        with(|s| {
            s.step_index = if s.step_index == Some(j as usize) {
                None
            } else {
                Some(j as usize)
            }
        });
        refresh(&ui);
    });
    on!(on_show_discover, |ui| {
        ui.global::<SyncPilot>().set_discover_visible(true);
    });
    on!(on_hide_discover, |ui| {
        ui.global::<SyncPilot>().set_discover_visible(false);
    });
    on!(on_browse_discover, |ui| {
        let owner = dialogs::foreground_owner();
        let weak = ui.as_weak();
        std::thread::spawn(move || {
            let r = dialogs::pick_folder(owner, "Choose the folder that holds your projects");
            let _ = weak.upgrade_in_event_loop(move |ui| match r {
                Ok(Some(p)) => discover_in(&ui, p),
                Ok(None) => {}
                Err(e) => ui.global::<SyncPilot>().set_error_text(e.message.into()),
            });
        });
    });
    on!(on_toggle_found, |ui, i, on| {
        with(|s| {
            if let Some(f) = s.found.get_mut(i as usize) {
                f.1 = on && !f.2;
            }
        });
        refresh(&ui);
    });
    on!(on_start_following, |ui| {
        let picked: Vec<Repo> = with(|s| {
            s.found
                .iter()
                .filter(|(_, c, f)| *c && !*f)
                .map(|(r, _, _)| r.clone())
                .collect()
        });
        let n = add_repos(&ui, picked);
        let sp = ui.global::<SyncPilot>();
        with(|s| s.found.clear());
        sp.set_discover_text(SharedString::new());
        sp.set_discover_visible(false);
        if n > 0 {
            sp.set_notice(format!("Now following {n} repositor{}. Choose Update all to bring them up to date now.", if n == 1 { "y" } else { "ies" }).into());
        }
        refresh(&ui);
    });
    on!(on_clone, |ui| {
        let sp = ui.global::<SyncPilot>();
        let url = sp.get_clone_url().trim().to_string();
        let Some(parent) = with(|s| s.discover_root.clone()) else {
            sp.set_error_text("Choose the folder to clone into first (step 1).".into());
            return;
        };
        sp.set_cloning(true);
        sp.set_error_text(SharedString::new());
        let weak = ui.as_weak();
        std::thread::spawn(move || {
            let result = update::clone(&url, &parent).map(|dir| discover::suggest_repo(&dir, &[]));
            let _ = weak.upgrade_in_event_loop(move |ui| {
                let sp = ui.global::<SyncPilot>();
                sp.set_cloning(false);
                match result {
                    Ok(repo) => {
                        let name = repo.name.clone();
                        add_repos(&ui, vec![repo]);
                        sp.set_clone_url(SharedString::new());
                        sp.set_discover_visible(false);
                        sp.set_notice(format!("Cloned {name} and started following it.").into());
                    }
                    Err(e) => sp.set_error_text(e.message.into()),
                }
                refresh(&ui);
            });
        });
    });
    on!(on_dismiss_error, |ui| {
        ui.global::<SyncPilot>().set_error_text(SharedString::new());
    });
    on!(on_dismiss_notice, |ui| {
        ui.global::<SyncPilot>().set_notice(SharedString::new());
    });

    refresh(ui);

    // Scheduler: a first check shortly after start (catch-up), then every minute.
    let timer = slint::Timer::default();
    let weak = ui.as_weak();
    timer.start(
        slint::TimerMode::Repeated,
        std::time::Duration::from_secs(60),
        move || {
            if let Some(ui) = weak.upgrade() {
                check_schedule(&ui);
            }
        },
    );
    let weak = ui.as_weak();
    slint::Timer::single_shot(std::time::Duration::from_secs(10), move || {
        if let Some(ui) = weak.upgrade() {
            check_schedule(&ui);
        }
    });
    with(|s| s.timer = Some(timer));
}

fn sample_repo(name: &str, branch: &str, commands: &[(&str, &str)], runs: Vec<Run>) -> Repo {
    Repo {
        id: name.into(),
        name: name.into(),
        root: format!("C:\\Users\\you\\code\\{name}"),
        remote: "origin".into(),
        branch: Some(branch.into()),
        commands: commands
            .iter()
            .map(|(l, c)| Command {
                label: (*l).into(),
                line: (*c).into(),
                cwd: ".".into(),
                enabled: true,
                timeout_s: 900,
            })
            .collect(),
        schedule: Schedule::default(),
        enabled: true,
        schedule_since: Some(unix_now() - 86_400),
        last_scheduled: Some(unix_now() - 3600),
        runs,
    }
}

fn sample_run(
    status: RunStatus,
    message: &str,
    fix: Fix,
    ago_s: i64,
    steps: Vec<cooltools_syncpilot::Step>,
) -> Run {
    let t = unix_now() - ago_s;
    Run {
        trigger: "schedule".into(),
        status,
        message: message.into(),
        fix,
        started: t - 20,
        finished: t,
        before: None,
        after: None,
        commits: vec![],
        steps,
    }
}

/// Fills the page with sample data for headless screenshots.
pub fn load_for_snapshot(ui: &AppWindow, select: Option<usize>) {
    use cooltools_syncpilot::Step;
    let step = |n: &str, st: StepStatus, secs: f64, out: &[&str]| Step {
        name: n.into(),
        status: st,
        seconds: secs,
        output: out.iter().map(|s| s.to_string()).collect(),
    };
    let mut web = sample_run(
        RunStatus::Updated,
        "Pulled 3 commits.",
        Fix::None,
        120,
        vec![
            step("Fetch", StepStatus::Ok, 1.2, &[]),
            step(
                "Fast-forward",
                StepStatus::Ok,
                0.1,
                &["Updating 1a2b3c4..5d6e7f8", "Fast-forward"],
            ),
            step(
                "bun install",
                StepStatus::Ok,
                4.8,
                &[
                    "bun install v1.2.0",
                    "+ react@19.0.0",
                    "",
                    "142 packages installed [4.71s]",
                ],
            ),
        ],
    );
    web.commits = vec![
        "Add settings page".into(),
        "Fix login redirect".into(),
        "Bump deps".into(),
    ];
    let repos = vec![
        sample_repo(
            "api",
            "main",
            &[("uv sync", "uv sync")],
            vec![sample_run(
                RunStatus::UpToDate,
                "Already up to date.",
                Fix::None,
                125,
                vec![],
            )],
        ),
        sample_repo("docs-old", "main", &[], vec![]),
        sample_repo(
            "infra",
            "main",
            &[("docker compose up", "docker compose up -d --build")],
            vec![sample_run(
                RunStatus::Failed,
                "Pulled 1 commit, but \u{201c}docker compose up\u{201d} failed. The rest were skipped.",
                Fix::OpenTerminal,
                130,
                vec![],
            )],
        ),
        sample_repo(
            "tools",
            "main",
            &[],
            vec![sample_run(
                RunStatus::Skipped,
                "Skipped: 3 files are uncommitted. Commit or stash them yourself, then update.",
                Fix::OpenFolder,
                128,
                vec![],
            )],
        ),
        sample_repo(
            "web",
            "main",
            &[
                ("bun install", "bun install"),
                ("bun run build", "bun run build"),
            ],
            vec![web],
        ),
    ];
    with(|s| {
        s.repos = repos;
        s.repos[1].enabled = false;
        s.selected = select.and_then(|i| s.repos.get(i)).map(|r| r.id.clone());
        s.run_index = Some(0);
        s.step_index = Some(2);
    });
    if let Some(r) = selected_repo() {
        show_schedule(&ui.global::<SyncPilot>(), &r.schedule);
    }
    refresh(ui);
}

/// Shows the first-run screen with sample search results.
pub fn discover_for_snapshot(ui: &AppWindow) {
    with(|s| {
        s.repos.clear();
        s.selected = None;
        s.found = ["api", "web", "docs-old"]
            .iter()
            .enumerate()
            .map(|(i, n)| {
                (
                    sample_repo(n, "main", &[("npm install", "npm install")], vec![]),
                    i < 2,
                    false,
                )
            })
            .collect();
    });
    let sp = ui.global::<SyncPilot>();
    sp.set_discover_folder("C:\\Users\\you\\code".into());
    sp.set_discover_text("Found 3 repositories. Pick the ones to follow.".into());
    refresh(ui);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batch_notice_counts_outcomes() {
        let b = |o| ("r".to_string(), o);
        let (title, body) = batch_notice(&[
            b(Some(RunStatus::Updated)),
            b(Some(RunStatus::Updated)),
            b(Some(RunStatus::UpToDate)),
            b(Some(RunStatus::Failed)),
        ]);
        assert!(title.contains("needs attention"));
        assert_eq!(body, "2 updated, 1 already up to date, 1 needs attention");
        let (title, body) = batch_notice(&[b(Some(RunStatus::UpToDate)), b(None), b(None)]);
        assert!(title.contains("needs attention"));
        assert_eq!(body, "1 already up to date, 2 need attention");
        let (title, _) = batch_notice(&[b(Some(RunStatus::Updated))]);
        assert!(title.contains("finished"));
    }

    #[test]
    fn relative_and_local_times() {
        assert_eq!(ago(100, 130), "just now");
        assert_eq!(ago(0, 600), "10 min ago");
        assert_eq!(ago(0, 7200), "2 h ago");
        assert_eq!(ago(0, 86_400 * 3), "3 days ago");
        // 2026-12-19 00:00 UTC; IST is +05:30.
        let d0 = 1_797_638_400;
        let off = 19_800;
        assert_eq!(when_local(d0 + 3 * 3600, d0, off), "today 08:30");
        assert_eq!(
            when_local(d0 + 3 * 3600 + 86_400, d0, off),
            "tomorrow 08:30"
        );
        assert_eq!(
            when_local(d0 + 3 * 3600 + 2 * 86_400, d0, off),
            "Mon 21 Dec 08:30"
        );
    }

    #[test]
    fn times_and_summaries() {
        assert_eq!(parse_time("8:05"), Some((8, 5)));
        assert_eq!(parse_time("24:00"), None);
        assert_eq!(parse_time("ab"), None);
        assert_eq!(summary(&[]), "0 repositories");
    }
}
