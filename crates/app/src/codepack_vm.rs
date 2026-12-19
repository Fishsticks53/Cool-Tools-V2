//! CodePack view-model. Inspection and packing run on worker threads with
//! progress and cancel; the chosen project is only ever read.

use crate::jsonlab_vm::human_size;
use crate::{AppWindow, CodePack};
use cooltools_codepack::scan::Inspection;
use cooltools_codepack::{Category, Control, Options, Progress, export, scan};
use slint::{ComponentHandle, ModelRc, SharedString, StandardListViewItem, VecModel};
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Default)]
struct State {
    root: Option<PathBuf>,
    inspection: Option<Arc<Inspection>>,
    cancel: Arc<AtomicBool>,
    generation: u64,
    result: Option<PathBuf>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

fn options(ui: &AppWindow) -> Options {
    let cp = ui.global::<CodePack>();
    Options {
        include_lockfiles: cp.get_include_lockfiles(),
        max_file_bytes: cp.get_max_file_kb().clamp(1, 65_536) as u64 * 1024,
        bundle_target_chars: cp.get_bundle_kchars().clamp(10, 5000) as usize * 1000,
    }
}

/// Starts a fresh run: cancels the previous one and returns its token.
fn new_run() -> (u64, Arc<AtomicBool>) {
    with_state(|s| {
        s.cancel.store(true, Ordering::Relaxed);
        s.cancel = Arc::new(AtomicBool::new(false));
        s.generation += 1;
        (s.generation, s.cancel.clone())
    })
}

fn is_current(generation: u64) -> bool {
    with_state(|s| s.generation == generation)
}

fn progress_reporter(ui: &AppWindow, generation: u64) -> impl Fn(Progress) + Sync + Send + 'static {
    let weak = ui.as_weak();
    move |p: Progress| {
        let text = match p {
            Progress::Scanning { files_seen } => format!("Looking at files… {files_seen} so far"),
            Progress::Bundling { done, total } => {
                format!("Writing bundles… {done} of {total} files")
            }
            Progress::Writing => "Writing the ZIP…".to_string(),
        };
        let _ = weak.upgrade_in_event_loop(move |ui| {
            if is_current(generation) {
                ui.global::<CodePack>().set_progress_text(text.into());
            }
        });
    }
}

fn show_inspection(ui: &AppWindow, insp: &Inspection) {
    let cp = ui.global::<CodePack>();
    cp.set_included(insp.included.len() as i32);
    cp.set_ignored(insp.count(Category::Ignored) as i32);
    cp.set_sensitive(insp.count(Category::Sensitive) as i32);
    cp.set_binary(insp.count(Category::Binary) as i32);
    cp.set_too_large(insp.count(Category::TooLarge) as i32);
    cp.set_unreadable(insp.count(Category::Unreadable) as i32);
    cp.set_pruned_dirs(insp.pruned_dirs() as i32);
    cp.set_included_size(human_size(insp.included_bytes as usize).into());
    let rows: Vec<ModelRc<StandardListViewItem>> = insp
        .omissions
        .iter()
        .map(|o| {
            let cells = [o.path.as_str(), o.category.label(), o.reason.as_str()]
                .map(|c| StandardListViewItem::from(SharedString::from(c)));
            ModelRc::new(VecModel::from(cells.to_vec()))
        })
        .collect();
    cp.set_omitted_rows(ModelRc::new(VecModel::from(rows)));
}

fn git_line(root: &std::path::Path) -> String {
    let g = cooltools_codepack::git::capture(root);
    if !g.captured {
        return if g.is_git_repo {
            "Git: couldn't read the state".into()
        } else {
            "Not a Git repository".into()
        };
    }
    let branch = g.branch.unwrap_or_else(|| "detached".into());
    let state = if g.working_tree_clean == Some(true) {
        "clean"
    } else {
        "uncommitted changes"
    };
    format!(
        "Git: {branch} · {} · {state}",
        g.commit_short.unwrap_or_default()
    )
}

fn inspect(ui: &AppWindow) {
    let Some(root) = with_state(|s| s.root.clone()) else {
        return;
    };
    let (generation, cancel) = new_run();
    let opts = options(ui);
    let cp = ui.global::<CodePack>();
    cp.set_phase(1);
    cp.set_progress_text("Looking at files…".into());
    cp.set_error_text(SharedString::new());
    cp.set_has_result(false);
    let report = progress_reporter(ui, generation);
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let result = {
            let ctl = Control {
                cancel: &cancel,
                progress: &report,
            };
            scan::inspect(&root, &opts, &ctl)
        };
        let git = result.as_ref().ok().map(|i| git_line(&i.root));
        let _ = weak.upgrade_in_event_loop(move |ui| {
            if !is_current(generation) {
                return;
            }
            let cp = ui.global::<CodePack>();
            match result {
                Ok(insp) => {
                    show_inspection(&ui, &insp);
                    cp.set_git_line(git.unwrap_or_default().into());
                    cp.set_phase(2);
                    with_state(|s| s.inspection = Some(Arc::new(insp)));
                }
                Err(e) => {
                    cp.set_phase(0);
                    if e.code != cooltools_core::ErrorCode::Cancelled {
                        cp.set_error_text(e.message.into());
                    }
                    with_state(|s| s.inspection = None);
                }
            }
            ui.global::<crate::Nav>().set_status("Ready".into());
        });
    });
}

fn pack(ui: &AppWindow) {
    let Some(insp) = with_state(|s| s.inspection.clone()) else {
        return;
    };
    let (generation, cancel) = new_run();
    let target = options(ui).bundle_target_chars;
    let out_dir = crate::outputs_dir();
    let cp = ui.global::<CodePack>();
    cp.set_phase(3);
    cp.set_progress_text("Writing bundles…".into());
    cp.set_error_text(SharedString::new());
    let report = progress_reporter(ui, generation);
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let result = {
            let ctl = Control {
                cancel: &cancel,
                progress: &report,
            };
            export::export(&insp, &out_dir, target, &ctl)
        };
        let _ = weak.upgrade_in_event_loop(move |ui| {
            if !is_current(generation) {
                return;
            }
            let cp = ui.global::<CodePack>();
            cp.set_phase(2);
            match result {
                Ok(a) => {
                    cp.set_has_result(true);
                    cp.set_result_path(a.path.display().to_string().into());
                    cp.set_result_detail(
                        format!(
                            "{} · {} bundle{} · route.md, manifest.json and omitted.md included",
                            human_size(a.size as usize),
                            a.bundles,
                            if a.bundles == 1 { "" } else { "s" }
                        )
                        .into(),
                    );
                    ui.global::<crate::Nav>()
                        .set_status(format!("Saved {}", a.path.display()).into());
                    with_state(|s| s.result = Some(a.path));
                }
                Err(e) => {
                    if e.code != cooltools_core::ErrorCode::Cancelled {
                        cp.set_error_text(e.message.into());
                    }
                }
            }
        });
    });
}

fn browse(ui: &AppWindow) {
    let owner = cooltools_platform::dialogs::foreground_owner();
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let picked =
            cooltools_platform::dialogs::pick_folder(owner, "Choose the project folder to pack");
        let _ = weak.upgrade_in_event_loop(move |ui| match picked {
            Ok(Some(path)) => {
                ui.global::<CodePack>()
                    .set_folder(path.display().to_string().into());
                with_state(|s| {
                    s.root = Some(path);
                    s.result = None;
                });
                inspect(&ui);
            }
            // Cancelled: keep the current folder and results (FR-X-003).
            Ok(None) => {}
            Err(e) => ui.global::<CodePack>().set_error_text(e.message.into()),
        });
    });
}

/// Wires the CodePack callbacks.
pub fn install(ui: &AppWindow) {
    let cp = ui.global::<CodePack>();
    let w = ui.as_weak();
    macro_rules! on {
        ($setter:ident, |$ui:ident| $body:expr) => {{
            let w = w.clone();
            cp.$setter(move || {
                if let Some($ui) = w.upgrade() {
                    $body
                }
            });
        }};
    }
    on!(on_browse, |ui| browse(&ui));
    on!(on_reinspect, |ui| inspect(&ui));
    on!(on_pack, |ui| pack(&ui));
    on!(on_cancel, |ui| {
        with_state(|s| s.cancel.store(true, Ordering::Relaxed));
        let cp = ui.global::<CodePack>();
        let had = with_state(|s| s.inspection.is_some());
        cp.set_phase(if had { 2 } else { 0 });
        with_state(|s| s.generation += 1);
    });
    on!(on_open_result, |ui| {
        if let Some(p) = with_state(|s| s.result.clone())
            && let Err(e) = cooltools_platform::shell::reveal_file(&p)
        {
            ui.global::<CodePack>().set_error_text(e.message.into());
        }
    });
    on!(on_copy_result_path, |ui| {
        let path = ui.global::<CodePack>().get_result_path().to_string();
        let cp = ui.global::<CodePack>();
        match cooltools_platform::clipboard::set_text(&path) {
            Ok(()) => cp.set_notice("Copied".into()),
            Err(e) => cp.set_error_text(e.message.into()),
        }
    });
    on!(on_dismiss_error, |ui| ui
        .global::<CodePack>()
        .set_error_text(SharedString::new()));
}

/// Inspects `folder` synchronously; used by the headless screenshot example.
#[doc(hidden)]
pub fn inspect_for_snapshot(ui: &AppWindow, folder: &std::path::Path) {
    let opts = options(ui);
    let result = cooltools_codepack::no_control(|c| scan::inspect(folder, &opts, c));
    let cp = ui.global::<CodePack>();
    cp.set_folder(folder.display().to_string().into());
    match result {
        Ok(insp) => {
            show_inspection(ui, &insp);
            cp.set_git_line(git_line(&insp.root).into());
            cp.set_phase(2);
        }
        Err(e) => cp.set_error_text(e.message.into()),
    }
}
