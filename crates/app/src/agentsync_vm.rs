//! AgentSync view-model. Files are small, so reads and plans run on the UI
//! thread; nothing is written until the user applies a reviewed plan.

use crate::{AgentStatus, AgentSync, AppWindow, DiffRow, ReviewItem};
use cooltools_agentsync::agents::{Env, shadowing_file};
use cooltools_agentsync::block::{self, Parsed};
use cooltools_agentsync::diff::{self, Tag};
use cooltools_agentsync::plan::{self, Change, OnDisk, State};
use cooltools_agentsync::presets::{self, Preset};
use cooltools_agentsync::state::{SyncState, state_file};
use cooltools_agentsync::{Agent, AgentLayer, InstructionSet, Mode, Scope};
use cooltools_platform::dialogs::{self, Filter};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::path::PathBuf;

struct VmState {
    env: Option<Env>,
    project: Option<PathBuf>,
    set: InstructionSet,
    disks: Vec<OnDisk>,
    presets: Vec<Preset>,
    sync: SyncState,
    plan: Vec<Change>,
}

thread_local! {
    static STATE: RefCell<Option<VmState>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut VmState) -> R) -> Option<R> {
    STATE.with(|s| s.borrow_mut().as_mut().map(f))
}

fn data_dir() -> PathBuf {
    cooltools_platform::dirs::data_dir()
}

fn agent_of_tab(tab: i32) -> Option<Agent> {
    match tab {
        1 => Some(Agent::Claude),
        2 => Some(Agent::Codex),
        3 => Some(Agent::Antigravity),
        _ => None,
    }
}

fn mode_index(m: Mode) -> i32 {
    match m {
        Mode::Inherit => 0,
        Mode::Append => 1,
        Mode::Replace => 2,
    }
}

fn mode_of(i: i32) -> Mode {
    match i {
        1 => Mode::Append,
        2 => Mode::Replace,
        _ => Mode::Inherit,
    }
}

fn tone(s: State) -> i32 {
    match s {
        State::Unchanged => 1,
        State::Create | State::UpdateSafe => 4,
        State::MissingManaged | State::DriftTargetOnly | State::DriftBoth => 2,
        State::Conflict => 3,
    }
}

fn scope_of(ui: &AppWindow) -> Option<Scope> {
    if ui.global::<AgentSync>().get_scope() == 0 {
        Some(Scope::User)
    } else {
        with(|s| s.project.clone()).flatten().map(Scope::Project)
    }
}

/// Re-reads every agent's file and rebuilds the editor from what is there.
fn refresh(ui: &AppWindow) {
    let a = ui.global::<AgentSync>();
    a.set_error_text(SharedString::new());
    let Some(env) = with(|s| s.env.clone()).flatten() else {
        a.set_error_text(
            "Couldn't find your user folder, so user-level files can't be located.".into(),
        );
        return;
    };
    let Some(scope) = scope_of(ui) else {
        with(|s| s.disks.clear());
        update_views(ui);
        return;
    };
    let mut disks = Vec::new();
    for agent in Agent::ALL {
        match plan::read_on_disk(agent, &scope, &env) {
            Ok(d) => disks.push(d),
            Err(e) => {
                a.set_error_text(e.message.into());
                return;
            }
        }
    }
    let blocks: Vec<Option<String>> = disks
        .iter()
        .map(|d| match &d.parsed {
            Parsed::Block { inner, .. } => Some(inner.clone()),
            _ => None,
        })
        .collect();
    let global = blocks.iter().flatten().next().cloned().unwrap_or_default();
    let mut set = InstructionSet {
        global: global.clone(),
        ..Default::default()
    };
    for (agent, b) in Agent::ALL.iter().zip(&blocks) {
        if let Some(b) = b
            && b.trim_end() != global.trim_end()
        {
            *set.layer_mut(*agent) = AgentLayer {
                mode: Mode::Replace,
                text: b.clone(),
            };
        }
    }
    let warning = Agent::ALL
        .iter()
        .filter_map(|ag| shadowing_file(*ag, &scope, &env))
        .map(|p| {
            format!(
                "Note: {} exists and Codex reads it instead of AGENTS.md.",
                p.display()
            )
        })
        .collect::<Vec<_>>()
        .join(" ");
    a.set_shadow_warning(warning.into());
    with(|s| {
        s.disks = disks;
        s.set = set;
    });
    load_tab(ui);
    update_views(ui);
}

/// Puts the current tab's text and mode into the editor.
fn load_tab(ui: &AppWindow) {
    let a = ui.global::<AgentSync>();
    let tab = a.get_tab();
    let (text, mode) = with(|s| match agent_of_tab(tab) {
        None => (s.set.global.clone(), Mode::Inherit),
        Some(ag) => {
            let l = s.set.layer(ag);
            (l.text.clone(), l.mode)
        }
    })
    .unwrap_or_default();
    a.set_editor_text(text.into());
    a.set_agent_mode(mode_index(mode));
}

/// Updates statuses and the preview after any change.
fn update_views(ui: &AppWindow) {
    let a = ui.global::<AgentSync>();
    let tab = a.get_tab();
    let which = a.get_preview_which();
    let no_scope = scope_of(ui).is_none();
    let (statuses, title, path, text) = with(|s| {
        let statuses: Vec<AgentStatus> = if s.disks.is_empty() {
            Agent::ALL
                .iter()
                .map(|ag| AgentStatus {
                    name: ag.name().into(),
                    state: if no_scope {
                        "choose a folder".into()
                    } else {
                        "not read".into()
                    },
                    tone: 0,
                    path: SharedString::new(),
                })
                .collect()
        } else {
            s.disks
                .iter()
                .map(|d| {
                    let st =
                        plan::classify(d, &s.set.effective(d.agent), s.sync.last_written(&d.path));
                    AgentStatus {
                        name: d.agent.name().into(),
                        state: st.label().into(),
                        tone: tone(st),
                        path: d.path.display().to_string().into(),
                    }
                })
                .collect()
        };
        let agent = agent_of_tab(tab).unwrap_or(Agent::Claude);
        let title = if tab == 0 {
            format!("WHAT {} GETS", agent.name().to_uppercase())
        } else {
            format!("{} FILE", agent.name().to_uppercase())
        };
        let (path, text) = match s.disks.iter().find(|d| d.agent == agent) {
            None => (String::new(), String::new()),
            Some(d) => {
                let text = if which == 1 {
                    if d.bytes.is_none() {
                        "(This file doesn't exist yet.)".to_string()
                    } else {
                        d.text.clone()
                    }
                } else {
                    block::apply(&d.text, &s.set.effective(agent))
                        .unwrap_or_else(|m| format!("(Can't update this file: {m})"))
                };
                (d.path.display().to_string(), text)
            }
        };
        (statuses, title, path, text)
    })
    .unwrap_or_default();
    a.set_statuses(ModelRc::new(VecModel::from(statuses)));
    a.set_preview_title(title.into());
    a.set_preview_path(path.into());
    a.set_preview_text(text.into());
}

fn selected_agents(ui: &AppWindow) -> Vec<Agent> {
    let a = ui.global::<AgentSync>();
    let mut v = Vec::new();
    if a.get_apply_claude() {
        v.push(Agent::Claude);
    }
    if a.get_apply_codex() {
        v.push(Agent::Codex);
    }
    if a.get_apply_antigravity() {
        v.push(Agent::Antigravity);
    }
    v
}

fn show_review_tab(ui: &AppWindow, i: usize) {
    let a = ui.global::<AgentSync>();
    let (path, summary, rows) = with(|s| {
        let Some(c) = s.plan.get(i) else { return (String::new(), String::new(), Vec::new()) };
        let rows: Vec<DiffRow> = match &c.diff {
            Some(lines) => lines
                .iter()
                .map(|l| DiffRow {
                    tag: match l.tag {
                        Tag::Same => 0,
                        Tag::Added => 1,
                        Tag::Removed => 2,
                    },
                    text: l.text.clone().into(),
                })
                .collect(),
            None => vec![DiffRow { tag: 0, text: "(Too large to show line by line.)".into() }],
        };
        let summary = match c.state {
            State::Conflict => format!("This file won't be changed. {}", c.note),
            State::Unchanged => "Already up to date; this file won't be written.".to_string(),
            st => {
                let (added, removed) = c.diff.as_deref().map(diff::stats).unwrap_or((0, 0));
                let base = format!("{added} line{} added, {removed} removed. Text outside the managed block is kept.", if added == 1 { "" } else { "s" });
                if st.needs_confirmation() {
                    format!("{base} The managed block was edited outside the app; applying replaces that edit.")
                } else {
                    base
                }
            }
        };
        (c.path.display().to_string(), summary, rows)
    })
    .unwrap_or_default();
    a.set_review_path(path.into());
    a.set_review_summary(summary.into());
    a.set_review_diff(ModelRc::new(VecModel::from(rows)));
}

fn review(ui: &AppWindow) {
    let a = ui.global::<AgentSync>();
    let Some(scope) = scope_of(ui) else {
        a.set_error_text("Choose the project folder first.".into());
        return;
    };
    let agents = selected_agents(ui);
    let result = with(|s| {
        let env = s
            .env
            .clone()
            .ok_or_else(|| cooltools_core::AppError::invalid("No user folder"))?;
        plan::plan(&s.set, &agents, &scope, &env, &s.sync)
    });
    match result {
        Some(Ok(p)) => {
            let items: Vec<ReviewItem> = p
                .iter()
                .map(|c| ReviewItem {
                    name: c.agent.name().into(),
                    path: c.path.display().to_string().into(),
                    state: c.state.label().into(),
                    tone: tone(c.state),
                    summary: SharedString::new(),
                })
                .collect();
            let needs = p
                .iter()
                .any(|c| c.state.writes() && c.state.needs_confirmation());
            let count = p.iter().filter(|c| c.state.writes()).count();
            with(|s| s.plan = p);
            a.set_review_items(ModelRc::new(VecModel::from(items)));
            a.set_needs_confirm(needs);
            a.set_confirm_drift(false);
            a.set_apply_count(count as i32);
            a.set_review_tab(0);
            show_review_tab(ui, 0);
            a.set_review_visible(true);
        }
        Some(Err(e)) => a.set_error_text(e.message.into()),
        None => {}
    }
}

fn apply(ui: &AppWindow) {
    let a = ui.global::<AgentSync>();
    let confirm = a.get_confirm_drift();
    let result = with(|s| {
        let r = plan::apply(&s.plan, confirm, &mut s.sync);
        let saved = s.sync.save(&state_file(&data_dir()));
        (r, saved)
    });
    match result {
        Some((Ok(n), saved)) => {
            a.set_review_visible(false);
            let mut msg = format!("Updated {n} file{}.", if n == 1 { "" } else { "s" });
            if let Err(e) = saved {
                msg.push_str(&format!(
                    " (Couldn't save the change record: {})",
                    e.message
                ));
            }
            a.set_notice(msg.into());
            refresh(ui);
        }
        Some((Err(e), _)) => {
            a.set_review_visible(false);
            a.set_error_text(e.message.into());
            refresh(ui);
        }
        None => {}
    }
}

fn preset_names(list: &[Preset]) -> Vec<SharedString> {
    list.iter()
        .map(|p| {
            if p.builtin {
                format!("{} (starter)", p.name).into()
            } else {
                p.name.clone().into()
            }
        })
        .collect()
}

fn show_presets(ui: &AppWindow, select: usize) {
    let a = ui.global::<AgentSync>();
    let (names, builtin) = with(|s| {
        let b = s.presets.get(select).is_some_and(|p| p.builtin);
        (preset_names(&s.presets), b)
    })
    .unwrap_or_default();
    a.set_preset_names(ModelRc::new(VecModel::from(names)));
    a.set_preset_index(select as i32);
    a.set_preset_builtin(builtin);
}

fn save_user_presets() -> Result<(), String> {
    with(|s| presets::save(&presets::presets_file(&data_dir()), &s.presets).map_err(|e| e.message))
        .unwrap_or(Ok(()))
}

fn preset_filters() -> Vec<Filter> {
    vec![Filter::new("AgentSync presets", "*.json")]
}

/// Wires the AgentSync callbacks.
pub fn install(ui: &AppWindow) {
    let mut all = presets::builtins();
    all.extend(presets::load(&presets::presets_file(&data_dir())));
    STATE.with(|s| {
        *s.borrow_mut() = Some(VmState {
            env: Env::from_system(),
            project: None,
            set: InstructionSet::default(),
            disks: Vec::new(),
            presets: all,
            sync: SyncState::load(&state_file(&data_dir())),
            plan: Vec::new(),
        })
    });
    show_presets(ui, 0);

    let a = ui.global::<AgentSync>();
    let w = ui.as_weak();
    macro_rules! on {
        ($setter:ident, |$ui:ident $(, $arg:ident)*| $body:expr) => {{
            let w = w.clone();
            a.$setter(move |$($arg),*| {
                if let Some($ui) = w.upgrade() {
                    $body
                }
            });
        }};
    }
    on!(on_scope_changed, |ui, _i| {
        ui.global::<AgentSync>().set_notice(SharedString::new());
        refresh(&ui);
    });
    on!(on_refresh, |ui| refresh(&ui));
    on!(on_tab_changed, |ui, _i| {
        load_tab(&ui);
        update_views(&ui);
    });
    on!(on_editor_edited, |ui, text| {
        let tab = ui.global::<AgentSync>().get_tab();
        with(|s| match agent_of_tab(tab) {
            None => s.set.global = text.to_string(),
            Some(ag) => s.set.layer_mut(ag).text = text.to_string(),
        });
        update_views(&ui);
    });
    on!(on_mode_changed, |ui, i| {
        let tab = ui.global::<AgentSync>().get_tab();
        if let Some(ag) = agent_of_tab(tab) {
            with(|s| {
                let global = s.set.global.clone();
                let l = s.set.layer_mut(ag);
                l.mode = mode_of(i);
                if l.mode == Mode::Replace && l.text.trim().is_empty() {
                    l.text = global;
                }
            });
            load_tab(&ui);
            update_views(&ui);
        }
    });
    on!(on_preview_changed, |ui, _i| update_views(&ui));
    on!(on_review, |ui| review(&ui));
    on!(on_review_tab_changed, |ui, i| show_review_tab(
        &ui,
        i.max(0) as usize
    ));
    on!(on_apply, |ui| apply(&ui));
    on!(on_close_review, |ui| ui
        .global::<AgentSync>()
        .set_review_visible(false));
    on!(on_dismiss_error, |ui| ui
        .global::<AgentSync>()
        .set_error_text(SharedString::new()));
    on!(on_load_preset, |ui| {
        let i = ui.global::<AgentSync>().get_preset_index().max(0) as usize;
        with(|s| {
            if let Some(p) = s.presets.get(i) {
                s.set = p.set.clone();
            }
        });
        load_tab(&ui);
        update_views(&ui);
        ui.global::<AgentSync>().set_notice(
            "Preset loaded into the editor. Nothing is written until you review and apply.".into(),
        );
    });
    on!(on_save_preset, |ui| {
        let a = ui.global::<AgentSync>();
        let name: String = a
            .get_new_preset_name()
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(80)
            .collect();
        if name.is_empty() {
            return;
        }
        let idx = with(|s| {
            let id = presets::new_id(&s.presets, &name);
            s.presets.push(Preset {
                id,
                name: name.clone(),
                description: String::new(),
                builtin: false,
                set: s.set.clone(),
            });
            s.presets.len() - 1
        })
        .unwrap_or(0);
        match save_user_presets() {
            Ok(()) => a.set_notice(format!("Saved preset \"{name}\".").into()),
            Err(e) => a.set_error_text(e.into()),
        }
        a.set_new_preset_name(SharedString::new());
        show_presets(&ui, idx);
    });
    on!(on_delete_preset, |ui| {
        let a = ui.global::<AgentSync>();
        let i = a.get_preset_index().max(0) as usize;
        let removed = with(|s| {
            if s.presets.get(i).is_some_and(|p| !p.builtin) {
                Some(s.presets.remove(i).name)
            } else {
                None
            }
        })
        .flatten();
        if let Some(name) = removed {
            match save_user_presets() {
                Ok(()) => a.set_notice(format!("Deleted preset \"{name}\".").into()),
                Err(e) => a.set_error_text(e.into()),
            }
            show_presets(&ui, 0);
        }
    });
    on!(on_export_presets, |ui| {
        let user: Vec<Preset> =
            with(|s| s.presets.iter().filter(|p| !p.builtin).cloned().collect())
                .unwrap_or_default();
        if user.is_empty() {
            ui.global::<AgentSync>()
                .set_error_text("You have no saved presets to export yet.".into());
            return;
        }
        let owner = dialogs::foreground_owner();
        let weak = ui.as_weak();
        std::thread::spawn(move || {
            let r = dialogs::save_file(
                owner,
                "Export presets",
                "agentsync-presets.json",
                &preset_filters(),
            );
            let result = match r {
                Ok(Some(p)) => presets::export(&p, &user)
                    .map(|_| Some(p))
                    .map_err(|e| e.message),
                Ok(None) => Ok(None),
                Err(e) => Err(e.message),
            };
            let _ = weak.upgrade_in_event_loop(move |ui| {
                let a = ui.global::<AgentSync>();
                match result {
                    Ok(Some(p)) => a.set_notice(format!("Exported to {}", p.display()).into()),
                    Ok(None) => {}
                    Err(e) => a.set_error_text(e.into()),
                }
            });
        });
    });
    on!(on_import_presets, |ui| {
        let owner = dialogs::foreground_owner();
        let weak = ui.as_weak();
        std::thread::spawn(move || {
            let r = dialogs::pick_file(owner, "Import presets", &preset_filters());
            let _ = weak.upgrade_in_event_loop(move |ui| {
                let a = ui.global::<AgentSync>();
                let path = match r {
                    Ok(Some(p)) => p,
                    Ok(None) => return,
                    Err(e) => return a.set_error_text(e.message.into()),
                };
                let added = with(|s| {
                    presets::import(&path, &s.presets).map(|added| {
                        let n = added.len();
                        s.presets.extend(added);
                        n
                    })
                });
                match added {
                    Some(Ok(n)) => {
                        let _ = save_user_presets().map_err(|e| a.set_error_text(e.into()));
                        a.set_notice(
                            format!("Imported {n} preset{}.", if n == 1 { "" } else { "s" }).into(),
                        );
                        let last = with(|s| s.presets.len().saturating_sub(1)).unwrap_or(0);
                        show_presets(&ui, last);
                    }
                    Some(Err(e)) => a.set_error_text(e.message.into()),
                    None => {}
                }
            });
        });
    });
    on!(on_browse_project, |ui| {
        let owner = dialogs::foreground_owner();
        let weak = ui.as_weak();
        std::thread::spawn(move || {
            let r = dialogs::pick_folder(owner, "Choose the project folder");
            let _ = weak.upgrade_in_event_loop(move |ui| match r {
                Ok(Some(p)) => {
                    ui.global::<AgentSync>()
                        .set_project_folder(p.display().to_string().into());
                    with(|s| s.project = Some(p));
                    refresh(&ui);
                }
                Ok(None) => {}
                Err(e) => ui.global::<AgentSync>().set_error_text(e.message.into()),
            });
        });
    });

    refresh(ui);
}

/// For the headless screenshot example: point at a project folder.
#[doc(hidden)]
pub fn set_project_for_snapshot(ui: &AppWindow, folder: &std::path::Path) {
    ui.global::<AgentSync>().set_scope(1);
    ui.global::<AgentSync>()
        .set_project_folder(folder.display().to_string().into());
    with(|s| s.project = Some(folder.to_path_buf()));
    refresh(ui);
}

/// For the headless screenshot example: open the review panel.
#[doc(hidden)]
pub fn review_for_snapshot(ui: &AppWindow) {
    review(ui);
}
