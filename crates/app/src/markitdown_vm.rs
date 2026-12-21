//! MarkItDown view-model. Files convert on up to two worker threads from a
//! shared queue (FR-MD-006); each result is saved to the outputs folder as
//! soon as it is ready, and a failure affects only its own file.

use crate::lines::LinesModel;
use crate::{AppWindow, FormatRow, MarkItDown, Nav, QueueRow};
use cooltools_markitdown::{FORMATS, convert_file, is_supported, output};
use cooltools_platform::{clipboard, dialogs, shell};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub const PAGE: i32 = 6;
const WORKERS: usize = 2;
const MAX_FOLDER_FILES: usize = 500;
const OUTPUT_SUB: &str = "markitdown";

#[derive(Clone)]
enum Status {
    Queued,
    Converting,
    Done {
        output: PathBuf,
        markdown: Arc<String>,
        format: &'static str,
    },
    Failed(String),
    Cancelled,
}

struct Item {
    id: u64,
    path: PathBuf,
    status: Status,
}

#[derive(Default)]
struct State {
    items: Vec<Item>,
    next_id: u64,
    selected: Option<u64>,
    queue: Arc<Mutex<VecDeque<(u64, PathBuf)>>>,
    cancel: Arc<AtomicBool>,
    workers: usize,
    formats_visible: bool,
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

fn row(item: &Item) -> QueueRow {
    let name = item
        .path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let folder = item
        .path
        .parent()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let (status, tone, detail, format) = match &item.status {
        Status::Queued => ("Waiting", 0, String::new(), ""),
        Status::Converting => ("Converting", 4, String::new(), ""),
        Status::Done { output, format, .. } => (
            "Done",
            1,
            format!(
                "Saved as {}",
                output
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            ),
            *format,
        ),
        Status::Failed(why) => ("Failed", 3, why.clone(), ""),
        Status::Cancelled => ("Cancelled", 2, String::new(), ""),
    };
    QueueRow {
        name: name.into(),
        folder: folder.into(),
        format: format.into(),
        status: status.into(),
        tone,
        detail: detail.into(),
    }
}

fn render(ui: &AppWindow) {
    let md = ui.global::<MarkItDown>();
    with(|s| {
        md.set_rows(model(s.items.iter().map(row).collect()));
        let sel = s
            .selected
            .and_then(|id| s.items.iter().position(|i| i.id == id));
        md.set_selected(sel.map(|i| i as i32).unwrap_or(-1));
        let count = |f: fn(&Status) -> bool| s.items.iter().filter(|i| f(&i.status)).count();
        let done = count(|st| matches!(st, Status::Done { .. }));
        let failed = count(|st| matches!(st, Status::Failed(_)));
        let waiting = count(|st| matches!(st, Status::Queued | Status::Converting));
        let busy = waiting > 0;
        md.set_busy(busy);
        let mut parts = Vec::new();
        if done > 0 {
            parts.push(format!("{done} done"));
        }
        if failed > 0 {
            parts.push(format!("{failed} failed"));
        }
        if waiting > 0 {
            parts.push(format!("{waiting} to go"));
        }
        md.set_summary(
            if parts.is_empty() {
                "Nothing in the queue.".to_string()
            } else {
                parts.join(" · ")
            }
            .into(),
        );
        md.set_formats_visible(s.formats_visible);

        let item = sel.map(|i| &s.items[i]);
        match item.map(|i| (&i.path, &i.status)) {
            Some((
                path,
                Status::Done {
                    markdown, format, ..
                },
            )) => {
                let lines = LinesModel::new(markdown.clone());
                md.set_preview_gutter(lines.gutter_chars() as i32);
                md.set_preview_max_chars(lines.max_row_chars() as i32);
                md.set_preview(ModelRc::new(lines));
                md.set_has_output(true);
                md.set_preview_title(
                    path.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default()
                        .into(),
                );
                let note = FORMATS
                    .iter()
                    .find(|f| f.name == *format)
                    .map(|f| format!("{format}: leaves out {}.", lowercase_first(f.drops)))
                    .filter(|_| !matches!(*format, "JSON" | "XML" | "Text"))
                    .unwrap_or_default();
                md.set_preview_note(note.into());
            }
            Some((path, st)) => {
                md.set_has_output(false);
                md.set_preview(model(Vec::new()));
                md.set_preview_title(
                    path.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default()
                        .into(),
                );
                md.set_preview_note(
                    match st {
                        Status::Failed(why) => why.clone(),
                        Status::Queued => "Waiting for its turn.".into(),
                        Status::Converting => "Converting…".into(),
                        Status::Cancelled => "Cancelled before it started.".into(),
                        Status::Done { .. } => String::new(),
                    }
                    .into(),
                );
            }
            None => {
                md.set_has_output(false);
                md.set_preview(model(Vec::new()));
                md.set_preview_title(SharedString::new());
                md.set_preview_note(
                    if s.items.is_empty() {
                        String::new()
                    } else {
                        "Pick a file to see its Markdown.".into()
                    }
                    .into(),
                );
            }
        }
    });
}

fn lowercase_first(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_lowercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// Supported files in `dir` and below (a few levels; skips hidden folders
/// and dependency folders).
fn collect_folder(dir: &Path) -> (Vec<PathBuf>, bool) {
    let mut out = Vec::new();
    let mut stack = vec![(dir.to_path_buf(), 0usize)];
    let mut truncated = false;
    while let Some((d, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                if depth < 4
                    && !name.starts_with('.')
                    && !matches!(name.as_str(), "node_modules" | "target" | "__pycache__")
                {
                    stack.push((p, depth + 1));
                }
            } else if ft.is_file() && is_supported(&p) {
                if out.len() >= MAX_FOLDER_FILES {
                    truncated = true;
                    break;
                }
                out.push(p);
            }
        }
    }
    out.sort();
    (out, truncated)
}

fn enqueue(ui: &AppWindow, paths: Vec<PathBuf>) {
    if paths.is_empty() {
        return;
    }
    let added = with(|s| {
        let mut n = 0;
        for p in paths {
            let pending = s
                .items
                .iter()
                .any(|i| i.path == p && matches!(i.status, Status::Queued | Status::Converting));
            if pending {
                continue;
            }
            let id = s.next_id;
            s.next_id += 1;
            s.items.push(Item {
                id,
                path: p.clone(),
                status: Status::Queued,
            });
            if let Ok(mut q) = s.queue.lock() {
                q.push_back((id, p));
            }
            if s.selected.is_none() {
                s.selected = Some(id);
            }
            n += 1;
        }
        s.cancel.store(false, Ordering::SeqCst);
        n
    });
    if added > 0 {
        start_workers(ui);
    }
    render(ui);
}

fn set_status(ui: &AppWindow, id: u64, status: Status) {
    with(|s| {
        if let Some(i) = s.items.iter_mut().find(|i| i.id == id) {
            i.status = status;
        }
    });
    render(ui);
}

fn start_workers(ui: &AppWindow) {
    let root = crate::outputs_dir();
    let (queue, cancel, to_start) = with(|s| {
        let pending = s.queue.lock().map(|q| q.len()).unwrap_or(0);
        let n = WORKERS.saturating_sub(s.workers).min(pending);
        s.workers += n;
        (s.queue.clone(), s.cancel.clone(), n)
    });
    for _ in 0..to_start {
        let queue = queue.clone();
        let cancel = cancel.clone();
        let root = root.clone();
        let weak = ui.as_weak();
        std::thread::spawn(move || {
            loop {
                let next = queue.lock().ok().and_then(|mut q| q.pop_front());
                let Some((id, path)) = next else { break };
                if cancel.load(Ordering::SeqCst) {
                    let _ = weak
                        .upgrade_in_event_loop(move |ui| set_status(&ui, id, Status::Cancelled));
                    continue;
                }
                let _ =
                    weak.upgrade_in_event_loop(move |ui| set_status(&ui, id, Status::Converting));
                let status = match convert_file(&path) {
                    Ok(c) => match output::write(&root, OUTPUT_SUB, &path, &c.markdown) {
                        Ok(out) => Status::Done {
                            output: out,
                            markdown: Arc::new(c.markdown),
                            format: c.format,
                        },
                        Err(e) => Status::Failed(format!(
                            "Converted, but couldn't save the result: {}",
                            e.message
                        )),
                    },
                    Err(f) => Status::Failed(f.reason),
                };
                let _ = weak.upgrade_in_event_loop(move |ui| set_status(&ui, id, status));
            }
            let _ = weak.upgrade_in_event_loop(|ui| {
                with(|s| s.workers = s.workers.saturating_sub(1));
                // Files added while this worker was finishing.
                start_workers(&ui);
            });
        });
    }
}

fn selected_done(s: &State) -> Option<(PathBuf, PathBuf, Arc<String>)> {
    let id = s.selected?;
    let item = s.items.iter().find(|i| i.id == id)?;
    match &item.status {
        Status::Done {
            output, markdown, ..
        } => Some((item.path.clone(), output.clone(), markdown.clone())),
        _ => None,
    }
}

pub fn install(ui: &AppWindow) {
    let md = ui.global::<MarkItDown>();
    md.set_formats(model(
        FORMATS
            .iter()
            .map(|f| FormatRow {
                name: f.name.into(),
                extensions: f
                    .extensions
                    .iter()
                    .map(|e| format!(".{e}"))
                    .collect::<Vec<_>>()
                    .join(" ")
                    .into(),
                keeps: f.keeps.into(),
                drops: f.drops.into(),
            })
            .collect(),
    ));
    render(ui);

    let w = ui.as_weak();
    md.on_add_files(move || {
        let owner = dialogs::foreground_owner();
        let weak = w.clone();
        std::thread::spawn(move || {
            let mut pattern: Vec<String> = Vec::new();
            for f in FORMATS.iter() {
                for e in f.extensions {
                    pattern.push(format!("*.{e}"));
                }
            }
            let filters = [
                dialogs::Filter::new("Supported documents", &pattern.join(";")),
                dialogs::Filter::new("All files", "*.*"),
            ];
            let r = dialogs::pick_files(owner, "Add documents to convert", &filters);
            let _ = weak.upgrade_in_event_loop(move |ui| match r {
                Ok(paths) => enqueue(&ui, paths),
                Err(e) => ui.global::<MarkItDown>().set_error_text(e.message.into()),
            });
        });
    });
    let w = ui.as_weak();
    md.on_add_folder(move || {
        let owner = dialogs::foreground_owner();
        let weak = w.clone();
        std::thread::spawn(move || {
            let r = dialogs::pick_folder(owner, "Add a folder of documents")
                .map(|d| d.map(|d| collect_folder(&d)));
            let _ = weak.upgrade_in_event_loop(move |ui| match r {
                Ok(Some((paths, truncated))) => {
                    let md = ui.global::<MarkItDown>();
                    if paths.is_empty() {
                        md.set_notice("No supported documents were found in that folder.".into());
                    } else if truncated {
                        md.set_notice(
                            format!(
                                "Added the first {MAX_FOLDER_FILES} documents from that folder."
                            )
                            .into(),
                        );
                    }
                    enqueue(&ui, paths);
                }
                Ok(None) => {}
                Err(e) => ui.global::<MarkItDown>().set_error_text(e.message.into()),
            });
        });
    });
    let w = ui.as_weak();
    md.on_cancel(move || {
        let Some(ui) = w.upgrade() else { return };
        with(|s| s.cancel.store(true, Ordering::SeqCst));
        ui.global::<MarkItDown>()
            .set_notice("Stopping after the files already converting.".into());
    });
    let w = ui.as_weak();
    md.on_clear_finished(move || {
        let Some(ui) = w.upgrade() else { return };
        with(|s| {
            s.items
                .retain(|i| matches!(i.status, Status::Queued | Status::Converting));
            if s.selected
                .is_some_and(|id| !s.items.iter().any(|i| i.id == id))
            {
                s.selected = None;
            }
        });
        render(&ui);
    });
    let w = ui.as_weak();
    md.on_select(move |row| {
        let Some(ui) = w.upgrade() else { return };
        with(|s| s.selected = s.items.get(row.max(0) as usize).map(|i| i.id));
        render(&ui);
    });
    let w = ui.as_weak();
    md.on_copy(move || {
        let Some(ui) = w.upgrade() else { return };
        if let Some((_, _, text)) = with(|s| selected_done(s)) {
            match clipboard::set_text(&text) {
                Ok(()) => ui.global::<Nav>().set_status("Copied the Markdown".into()),
                Err(e) => ui.global::<MarkItDown>().set_error_text(e.message.into()),
            }
        }
    });
    let w = ui.as_weak();
    md.on_show_file(move || {
        let Some(ui) = w.upgrade() else { return };
        if let Some((_, out, _)) = with(|s| selected_done(s))
            && let Err(e) = shell::reveal_file(&out)
        {
            ui.global::<MarkItDown>().set_error_text(e.message.into());
        }
    });
    let w = ui.as_weak();
    md.on_save_as(move || {
        let Some((input, _, text)) = with(|s| selected_done(s)) else {
            return;
        };
        let owner = dialogs::foreground_owner();
        let weak = w.clone();
        std::thread::spawn(move || {
            let name = format!("{}.md", output::safe_stem(&input));
            let filters = [dialogs::Filter::new("Markdown", "*.md")];
            let r =
                dialogs::save_file(owner, "Save the Markdown", &name, &filters).and_then(
                    |p| match p {
                        Some(p) => cooltools_core::storage::write_atomic(&p, text.as_bytes())
                            .map(|_| Some(p)),
                        None => Ok(None),
                    },
                );
            let _ = weak.upgrade_in_event_loop(move |ui| match r {
                Ok(Some(p)) => ui
                    .global::<Nav>()
                    .set_status(format!("Saved {}", p.display()).into()),
                Ok(None) => {}
                Err(e) => ui.global::<MarkItDown>().set_error_text(e.message.into()),
            });
        });
    });
    let w = ui.as_weak();
    md.on_open_output(move || {
        let Some(ui) = w.upgrade() else { return };
        let dir = crate::outputs_dir().join(OUTPUT_SUB);
        let r = std::fs::create_dir_all(&dir)
            .map_err(|e| cooltools_core::AppError::io("create the folder", &e))
            .and_then(|_| shell::open_folder(&dir));
        if let Err(e) = r {
            ui.global::<MarkItDown>().set_error_text(e.message.into());
        }
    });
    let w = ui.as_weak();
    md.on_toggle_formats(move || {
        let Some(ui) = w.upgrade() else { return };
        with(|s| s.formats_visible = !s.formats_visible);
        render(&ui);
    });
    let w = ui.as_weak();
    md.on_dismiss_error(move || {
        if let Some(ui) = w.upgrade() {
            ui.global::<MarkItDown>()
                .set_error_text(SharedString::new());
        }
    });
    let w = ui.as_weak();
    md.on_dismiss_notice(move || {
        if let Some(ui) = w.upgrade() {
            ui.global::<MarkItDown>().set_notice(SharedString::new());
        }
    });
}

/// For headless screenshots: converts `paths` on this thread into `root`.
pub fn convert_for_snapshot(ui: &AppWindow, paths: &[PathBuf], root: &Path) {
    for p in paths {
        let id = with(|s| {
            let id = s.next_id;
            s.next_id += 1;
            s.items.push(Item {
                id,
                path: p.clone(),
                status: Status::Queued,
            });
            id
        });
        let status = match convert_file(p) {
            Ok(c) => match output::write(root, OUTPUT_SUB, p, &c.markdown) {
                Ok(out) => Status::Done {
                    output: out,
                    markdown: Arc::new(c.markdown),
                    format: c.format,
                },
                Err(e) => Status::Failed(e.message),
            },
            Err(f) => Status::Failed(f.reason),
        };
        set_status(ui, id, status);
    }
    with(|s| s.selected = s.items.first().map(|i| i.id));
    render(ui);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_scan_finds_supported_files_only() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("a.docx"), "x").unwrap();
        std::fs::write(t.path().join("b.exe"), "x").unwrap();
        std::fs::create_dir_all(t.path().join("sub")).unwrap();
        std::fs::write(t.path().join("sub").join("c.csv"), "x").unwrap();
        std::fs::create_dir_all(t.path().join("node_modules")).unwrap();
        std::fs::write(t.path().join("node_modules").join("d.md"), "x").unwrap();
        let (found, truncated) = collect_folder(t.path());
        let names: Vec<String> = found
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["a.docx", "c.csv"]);
        assert!(!truncated);
        assert_eq!(lowercase_first("Images"), "images");
    }
}
