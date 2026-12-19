//! JSONLab view-model: holds the documents in Rust, feeds the hybrid editor
//! and runs every action on a worker thread so the window never freezes.

use crate::lines::LinesModel;
use crate::{AppWindow, JsonLab};
use cooltools_jsonlab::actions::{self, Action, ActionError};
use cooltools_jsonlab::diff::DiffItem;
use cooltools_jsonlab::format::minify;
use cooltools_jsonlab::parse::{ParseError, parse};
use cooltools_platform::dialogs::{self, Filter, Owner};
use slint::{ComponentHandle, Model, ModelRc, SharedString, StandardListViewItem, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// Documents up to this size open in the editable text box (owner decision,
/// option A). The stock text box re-lays out the whole document per
/// keystroke, about 20 ms at 32 KB; bigger documents use the viewer.
pub const EDIT_LIMIT: usize = 32 * 1024;

/// Files bigger than this are refused when opened.
pub const OPEN_LIMIT: usize = 64 * 1024 * 1024;

/// Values longer than this are shortened in result tables (the full value
/// is in the copied or saved output).
const CELL_CHARS: usize = 300;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pane {
    Input,
    Right,
}

#[derive(Default)]
struct Doc {
    text: Arc<String>,
    viewer: Option<Rc<LinesModel>>,
}

#[derive(Default)]
struct State {
    input: Doc,
    right: Doc,
    output: Arc<String>,
    output_ext: &'static str,
    error: Option<(Pane, ParseError)>,
    generation: u64,
    find_from: usize,
    query_rows: Vec<Vec<String>>,
    diff_rows: Vec<Vec<String>>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

pub fn human_size(bytes: usize) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

fn line_count(text: &str) -> usize {
    if text.is_empty() {
        0
    } else {
        text.bytes().filter(|b| *b == b'\n').count() + usize::from(!text.ends_with('\n'))
    }
}

fn doc_info(text: &str) -> String {
    if text.is_empty() {
        return "Empty".into();
    }
    let lines = line_count(text);
    format!(
        "{} · {} line{}",
        human_size(text.len()),
        lines,
        if lines == 1 { "" } else { "s" }
    )
}

fn large_note(len: usize) -> String {
    format!(
        "This document is {}, so it opens in the fast viewer. Typing is available up to {}; every action still works on the whole document.",
        human_size(len),
        human_size(EDIT_LIMIT)
    )
}

/// Converts a 0-based character position to a byte offset in `text`.
fn char_to_byte(text: &str, chars: usize) -> usize {
    text.char_indices()
        .nth(chars)
        .map_or(text.len(), |(b, _)| b)
}

fn table_rows(rows: &[Vec<String>]) -> ModelRc<ModelRc<StandardListViewItem>> {
    let outer: Vec<ModelRc<StandardListViewItem>> = rows
        .iter()
        .map(|r| {
            let cells: Vec<StandardListViewItem> = r
                .iter()
                .map(|c| StandardListViewItem::from(SharedString::from(c.as_str())))
                .collect();
            ModelRc::new(VecModel::from(cells))
        })
        .collect();
    ModelRc::new(VecModel::from(outer))
}

fn shorten(s: String) -> String {
    if s.chars().count() <= CELL_CHARS {
        s
    } else {
        let cut: String = s.chars().take(CELL_CHARS).collect();
        format!("{cut}…")
    }
}

/// Puts `text` into a pane, choosing the editor or the viewer by size.
fn show_doc(ui: &AppWindow, pane: Pane, text: String) {
    let jl = ui.global::<JsonLab>();
    let len = text.len();
    let text = Arc::new(text);
    let viewer = (len > EDIT_LIMIT).then(|| Rc::new(LinesModel::new(text.clone())));
    match pane {
        Pane::Input => {
            jl.set_input_editable(viewer.is_none());
            match &viewer {
                Some(m) => {
                    jl.set_input_max_chars(m.max_row_chars() as i32);
                    jl.set_input_gutter(m.gutter_chars().max(3) as i32);
                    jl.set_input_lines(ModelRc::from(
                        m.clone() as Rc<dyn Model<Data = crate::ViewLine>>
                    ));
                    jl.set_input_note(large_note(len).into());
                    jl.set_input_text(SharedString::new());
                }
                None => {
                    jl.set_input_lines(ModelRc::default());
                    jl.set_input_note(SharedString::new());
                    jl.set_input_text(text.as_str().into());
                }
            }
            jl.set_input_info(doc_info(&text).into());
            with_state(|s| {
                s.input = Doc {
                    text: text.clone(),
                    viewer,
                };
                s.find_from = 0;
            });
            validate_input(ui);
        }
        Pane::Right => {
            jl.set_right_editable(viewer.is_none());
            match &viewer {
                Some(m) => {
                    jl.set_right_max_chars(m.max_row_chars() as i32);
                    jl.set_right_gutter(m.gutter_chars().max(3) as i32);
                    jl.set_right_lines(ModelRc::from(
                        m.clone() as Rc<dyn Model<Data = crate::ViewLine>>
                    ));
                    jl.set_right_note(large_note(len).into());
                    jl.set_right_text(SharedString::new());
                }
                None => {
                    jl.set_right_lines(ModelRc::default());
                    jl.set_right_note(SharedString::new());
                    jl.set_right_text(text.as_str().into());
                }
            }
            jl.set_right_info(doc_info(&text).into());
            with_state(|s| s.right = Doc { text, viewer });
        }
    }
}

/// Updates the "Valid JSON" chip. Small documents are checked inline; big
/// ones on a worker thread.
fn validate_input(ui: &AppWindow) {
    let jl = ui.global::<JsonLab>();
    let text = with_state(|s| s.input.text.clone());
    if text.trim().is_empty() {
        jl.set_input_state("Empty".into());
        jl.set_input_tone(0);
        return;
    }
    let apply = |ui: &AppWindow, result: Result<(), ParseError>| {
        let jl = ui.global::<JsonLab>();
        match result {
            Ok(()) => {
                jl.set_input_state("Valid JSON".into());
                jl.set_input_tone(1);
            }
            Err(e) => {
                jl.set_input_state(
                    format!("Not valid JSON · line {}, col {}", e.line, e.column).into(),
                );
                jl.set_input_tone(3);
            }
        }
    };
    if text.len() <= EDIT_LIMIT {
        apply(ui, parse(&text).map(|_| ()));
    } else {
        jl.set_input_state("Checking…".into());
        jl.set_input_tone(0);
        let weak = ui.as_weak();
        std::thread::spawn(move || {
            let result = parse(&text).map(|_| ());
            let _ = weak.upgrade_in_event_loop(move |ui| {
                // Ignore if the document changed meanwhile.
                if with_state(|s| Arc::ptr_eq(&s.input.text, &text)) {
                    apply(&ui, result);
                }
            });
        });
    }
}

fn show_output(ui: &AppWindow, title: &str, text: String, ext: &'static str) {
    let jl = ui.global::<JsonLab>();
    let len = text.len();
    let text = Arc::new(text);
    jl.set_has_output(true);
    jl.set_output_title(title.into());
    jl.set_output_info(doc_info(&text).into());
    if len > EDIT_LIMIT {
        let m = Rc::new(LinesModel::new(text.clone()));
        jl.set_output_max_chars(m.max_row_chars() as i32);
        jl.set_output_gutter(m.gutter_chars().max(3) as i32);
        jl.set_output_editable(false);
        jl.set_output_lines(ModelRc::from(m as Rc<dyn Model<Data = crate::ViewLine>>));
        jl.set_output_text(SharedString::new());
    } else {
        jl.set_output_editable(true);
        jl.set_output_lines(ModelRc::default());
        jl.set_output_text(text.as_str().into());
    }
    with_state(|s| {
        s.output = text;
        s.output_ext = ext;
    });
}

fn show_error(ui: &AppWindow, pane: Pane, err: &ActionError, source_text: &str) {
    let jl = ui.global::<JsonLab>();
    jl.set_error_visible(true);
    match &err.location {
        Some(loc) => {
            let (code, caret) = loc.snippet(source_text);
            jl.set_error_title(
                format!(
                    "{} at line {}, column {}",
                    loc.message, loc.line, loc.column
                )
                .into(),
            );
            jl.set_error_body(SharedString::new());
            jl.set_error_code_line(code.into());
            jl.set_error_caret_line(caret.into());
            jl.set_error_can_locate(true);
            with_state(|s| s.error = Some((pane, loc.clone())));
        }
        None => {
            jl.set_error_title("That didn't work".into());
            jl.set_error_body(err.message.clone().into());
            jl.set_error_code_line(SharedString::new());
            jl.set_error_caret_line(SharedString::new());
            jl.set_error_can_locate(false);
            with_state(|s| s.error = None);
        }
    }
}

fn clear_error(ui: &AppWindow) {
    ui.global::<JsonLab>().set_error_visible(false);
    with_state(|s| s.error = None);
}

fn set_notice(ui: &AppWindow, text: &str) {
    let jl = ui.global::<JsonLab>();
    jl.set_notice(text.into());
    let weak = ui.as_weak();
    let shown: SharedString = text.into();
    slint::Timer::single_shot(std::time::Duration::from_secs(4), move || {
        if let Some(ui) = weak.upgrade() {
            let jl = ui.global::<JsonLab>();
            if jl.get_notice() == shown {
                jl.set_notice(SharedString::new());
            }
        }
    });
}

fn begin_busy(ui: &AppWindow, text: &str) -> u64 {
    let jl = ui.global::<JsonLab>();
    jl.set_busy(true);
    jl.set_busy_text(text.into());
    ui.global::<crate::Nav>().set_status(text.into());
    with_state(|s| {
        s.generation += 1;
        s.generation
    })
}

fn end_busy(ui: &AppWindow, generation: u64) -> bool {
    let current = with_state(|s| s.generation == generation);
    if current {
        ui.global::<JsonLab>().set_busy(false);
        ui.global::<crate::Nav>().set_status("Ready".into());
    }
    current
}

fn run_action(ui: &AppWindow, index: i32) {
    let Some(action) = usize::try_from(index)
        .ok()
        .and_then(|i| Action::ALL.get(i).copied())
    else {
        return;
    };
    let input = with_state(|s| s.input.text.clone());
    if input.trim().is_empty() {
        show_error(
            ui,
            Pane::Input,
            &ActionError {
                message: "Paste some JSON on the left or open a file first.".into(),
                location: None,
            },
            "",
        );
        return;
    }
    let generation = begin_busy(ui, &format!("{}…", action.label()));
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let result = actions::run(action, &input);
        let _ = weak.upgrade_in_event_loop(move |ui| {
            if !end_busy(&ui, generation) {
                return;
            }
            match result {
                Ok(out) => {
                    clear_error(&ui);
                    show_output(
                        &ui,
                        &format!("OUTPUT · {}", action.label().to_uppercase()),
                        out,
                        action.output_extension(),
                    );
                }
                Err(e) => {
                    // Don't leave an older result on screen next to the error.
                    let jl = ui.global::<JsonLab>();
                    jl.set_has_output(false);
                    jl.set_output_title("OUTPUT".into());
                    jl.set_output_info(SharedString::new());
                    with_state(|s| s.output = Arc::default());
                    show_error(&ui, Pane::Input, &e, &input);
                }
            }
        });
    });
}

fn run_query(ui: &AppWindow, explicit: bool) {
    let jl = ui.global::<JsonLab>();
    let path = jl.get_query_text().to_string();
    let input = with_state(|s| s.input.text.clone());
    if input.trim().is_empty() {
        jl.set_query_summary("Paste some JSON on the left or open a file first.".into());
        return;
    }
    // Live querying while typing is limited to editor-sized documents.
    if !explicit && input.len() > EDIT_LIMIT {
        jl.set_query_summary("Press Enter or Run to query this large document.".into());
        return;
    }
    let generation = begin_busy(ui, "Querying…");
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let result = actions::query(&input, &path);
        let _ = weak.upgrade_in_event_loop(move |ui| {
            if !end_busy(&ui, generation) {
                return;
            }
            let jl = ui.global::<JsonLab>();
            match result {
                Ok(r) => {
                    let n = r.matches.len();
                    jl.set_query_summary(
                        match n {
                            0 => "No matches.".to_string(),
                            1 => "1 match.".to_string(),
                            n => format!("{n} matches."),
                        }
                        .into(),
                    );
                    let rows: Vec<Vec<String>> = r
                        .matches
                        .into_iter()
                        .map(|(p, v)| vec![p, shorten(v)])
                        .collect();
                    jl.set_query_rows(table_rows(&rows));
                    with_state(|s| s.query_rows = rows);
                    show_output(&ui, "OUTPUT · JSONPATH RESULTS", r.output, "json");
                    clear_error(&ui);
                }
                Err(e) => {
                    if e.location.is_some() {
                        show_error(&ui, Pane::Input, &e, &input);
                        jl.set_query_summary("The input isn't valid JSON yet.".into());
                    } else {
                        jl.set_query_summary(e.message.into());
                    }
                    jl.set_query_rows(ModelRc::default());
                    with_state(|s| s.query_rows.clear());
                }
            }
        });
    });
}

fn describe_diff(items: &[DiffItem]) -> String {
    use cooltools_jsonlab::diff::DiffKind::*;
    if items.is_empty() {
        return "No differences. Key order and number spelling (1 vs 1.0) are ignored.".into();
    }
    let count = |k| items.iter().filter(|i| i.kind == k).count();
    let mut parts = Vec::new();
    for (k, label) in [
        (Added, "added"),
        (Removed, "removed"),
        (Changed, "changed"),
        (TypeChanged, "type changed"),
    ] {
        let n = count(k);
        if n > 0 {
            parts.push(format!("{n} {label}"));
        }
    }
    format!(
        "{} difference{}: {}.",
        items.len(),
        if items.len() == 1 { "" } else { "s" },
        parts.join(", ")
    )
}

fn run_diff(ui: &AppWindow) {
    let (left, right) = with_state(|s| (s.input.text.clone(), s.right.text.clone()));
    let jl = ui.global::<JsonLab>();
    if left.trim().is_empty() || right.trim().is_empty() {
        jl.set_diff_summary("Put JSON on both sides first.".into());
        return;
    }
    let generation = begin_busy(ui, "Comparing…");
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let result = actions::diff_texts(&left, &right);
        let _ = weak.upgrade_in_event_loop(move |ui| {
            if !end_busy(&ui, generation) {
                return;
            }
            let jl = ui.global::<JsonLab>();
            match result {
                Ok(items) => {
                    clear_error(&ui);
                    jl.set_diff_summary(describe_diff(&items).into());
                    let rows: Vec<Vec<String>> = items
                        .iter()
                        .map(|i| {
                            vec![
                                i.kind.label().to_string(),
                                actions::display_pointer(&i.path),
                                i.old
                                    .as_ref()
                                    .map(|v| shorten(minify(v)))
                                    .unwrap_or_default(),
                                i.new
                                    .as_ref()
                                    .map(|v| shorten(minify(v)))
                                    .unwrap_or_default(),
                            ]
                        })
                        .collect();
                    jl.set_diff_rows(table_rows(&rows));
                    with_state(|s| s.diff_rows = rows);
                }
                Err(e) => {
                    let left_side = e.message.starts_with("Left");
                    show_error(
                        &ui,
                        if left_side { Pane::Input } else { Pane::Right },
                        &e,
                        if left_side { &left } else { &right },
                    );
                    if !left_side {
                        jl.set_error_can_locate(false);
                    }
                    jl.set_diff_summary(SharedString::new());
                    jl.set_diff_rows(ModelRc::default());
                }
            }
        });
    });
}

fn locate_error(ui: &AppWindow) {
    let Some((pane, loc)) = with_state(|s| s.error.clone()) else {
        return;
    };
    if pane != Pane::Input {
        return;
    }
    let jl = ui.global::<JsonLab>();
    let (text, viewer) = with_state(|s| (s.input.text.clone(), s.input.viewer.clone()));
    match viewer {
        None => {
            let start = char_to_byte(&text, loc.position);
            let end = text[start..]
                .chars()
                .next()
                .map_or(start, |c| start + c.len_utf8());
            jl.set_select_anchor(start as i32);
            jl.set_select_focus(end as i32);
            jl.set_select_request(jl.get_select_request() + 1);
        }
        Some(m) => {
            if let Some(row) = m.row_for_line(loc.line) {
                m.set_marked(Some(row));
                jl.set_input_scroll(-1);
                jl.set_input_scroll(row as i32);
            }
        }
    }
}

fn find_next(ui: &AppWindow) {
    let jl = ui.global::<JsonLab>();
    let needle = jl.get_find_text().to_string();
    if needle.is_empty() {
        return;
    }
    let (text, viewer, from) =
        with_state(|s| (s.input.text.clone(), s.input.viewer.clone(), s.find_from));
    let from = from.min(text.len());
    let hit = text[from..]
        .find(&needle)
        .map(|i| i + from)
        .or_else(|| text[..from].find(&needle));
    let Some(at) = hit else {
        set_notice(ui, "Not found");
        ui.global::<crate::Nav>()
            .set_status(format!("\"{needle}\" was not found").into());
        return;
    };
    with_state(|s| s.find_from = at + needle.len());
    match viewer {
        None => {
            jl.set_select_anchor(at as i32);
            jl.set_select_focus((at + needle.len()) as i32);
            jl.set_select_request(jl.get_select_request() + 1);
        }
        Some(m) => {
            if let Some(row) = m.row_for_offset(at) {
                m.set_marked(Some(row));
                jl.set_input_scroll(-1);
                jl.set_input_scroll(row as i32);
            }
        }
    }
    let line = text[..at].bytes().filter(|b| *b == b'\n').count() + 1;
    ui.global::<crate::Nav>()
        .set_status(format!("Found \"{needle}\" on line {line}").into());
}

fn json_filters() -> Vec<Filter> {
    vec![
        Filter::new("JSON, YAML and TOML", "*.json;*.yaml;*.yml;*.toml"),
        Filter::new("All files", "*.*"),
    ]
}

fn read_text_file(path: &std::path::Path) -> Result<String, String> {
    let meta =
        std::fs::metadata(path).map_err(|e| format!("Couldn't open {}: {e}", path.display()))?;
    if meta.len() as usize > OPEN_LIMIT {
        return Err(format!(
            "{} is {}; JSONLab opens files up to {}.",
            path.display(),
            human_size(meta.len() as usize),
            human_size(OPEN_LIMIT)
        ));
    }
    let bytes =
        std::fs::read(path).map_err(|e| format!("Couldn't read {}: {e}", path.display()))?;
    let mut text =
        String::from_utf8(bytes).map_err(|_| format!("{} isn't UTF-8 text.", path.display()))?;
    if text.starts_with('\u{feff}') {
        text.remove(0);
    }
    Ok(text)
}

fn open_file(ui: &AppWindow, pane: Pane) {
    let owner: Owner = dialogs::foreground_owner();
    let weak = ui.as_weak();
    ui.global::<crate::Nav>()
        .set_status("Choose a file…".into());
    std::thread::spawn(move || {
        let picked = dialogs::pick_file(owner, "Open a JSON, YAML or TOML file", &json_filters());
        let loaded = match picked {
            Ok(Some(path)) => Some(read_text_file(&path).map(|t| (path, t))),
            Ok(None) => None,
            Err(e) => Some(Err(e.message)),
        };
        let _ = weak.upgrade_in_event_loop(move |ui| {
            let nav = ui.global::<crate::Nav>();
            match loaded {
                None => nav.set_status("Ready".into()),
                Some(Ok((path, text))) => {
                    nav.set_status(format!("Opened {}", path.display()).into());
                    clear_error(&ui);
                    show_doc(&ui, pane, text);
                }
                Some(Err(msg)) => {
                    nav.set_status("Ready".into());
                    show_error(
                        &ui,
                        pane,
                        &ActionError {
                            message: msg,
                            location: None,
                        },
                        "",
                    );
                }
            }
        });
    });
}

fn save_output(ui: &AppWindow) {
    let (text, ext) = with_state(|s| (s.output.clone(), s.output_ext));
    if text.is_empty() {
        return;
    }
    let owner = dialogs::foreground_owner();
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let ext = if ext.is_empty() { "json" } else { ext };
        let filters = [
            Filter::new(&format!("{} file", ext.to_uppercase()), &format!("*.{ext}")),
            Filter::new("All files", "*.*"),
        ];
        let picked = dialogs::save_file(owner, "Save output", &format!("output.{ext}"), &filters);
        let result: Result<Option<String>, String> = match picked {
            Ok(Some(path)) => {
                let mut body = text.as_str().to_string();
                if !body.ends_with('\n') {
                    body.push('\n');
                }
                cooltools_core::storage::write_atomic(&path, body.as_bytes())
                    .map(|_| Some(path.display().to_string()))
                    .map_err(|e| e.message)
            }
            Ok(None) => Ok(None),
            Err(e) => Err(e.message),
        };
        let _ = weak.upgrade_in_event_loop(move |ui| match result {
            Ok(Some(p)) => {
                set_notice(&ui, "Saved");
                ui.global::<crate::Nav>()
                    .set_status(format!("Saved to {p}").into());
            }
            Ok(None) => {}
            Err(msg) => show_error(
                &ui,
                Pane::Input,
                &ActionError {
                    message: msg,
                    location: None,
                },
                "",
            ),
        });
    });
}

fn copy_output(ui: &AppWindow) {
    let text = with_state(|s| s.output.clone());
    match cooltools_platform::clipboard::set_text(&text) {
        Ok(()) => set_notice(ui, &format!("Copied {}", human_size(text.len()))),
        Err(e) => show_error(
            ui,
            Pane::Input,
            &ActionError {
                message: e.message,
                location: None,
            },
            "",
        ),
    }
}

fn sort_table(ui: &AppWindow, which: i32, column: i32, ascending: bool) {
    let col = column.max(0) as usize;
    let jl = ui.global::<JsonLab>();
    with_state(|s| {
        let rows = if which == 1 {
            &mut s.query_rows
        } else {
            &mut s.diff_rows
        };
        rows.sort_by(|a, b| {
            let o = a.get(col).cmp(&b.get(col));
            if ascending { o } else { o.reverse() }
        });
        let model = table_rows(rows);
        if which == 1 {
            jl.set_query_rows(model);
        } else {
            jl.set_diff_rows(model);
        }
    });
}

/// Wires the JSONLab callbacks.
pub fn install(ui: &AppWindow) {
    let jl = ui.global::<JsonLab>();
    let w = ui.as_weak();

    jl.on_input_edited({
        let w = w.clone();
        move |text| {
            let Some(ui) = w.upgrade() else { return };
            let text = text.to_string();
            if text.len() > EDIT_LIMIT {
                // A big paste: move to the viewer.
                show_doc(&ui, Pane::Input, text);
            } else {
                ui.global::<JsonLab>()
                    .set_input_info(doc_info(&text).into());
                with_state(|s| {
                    s.input = Doc {
                        text: Arc::new(text),
                        viewer: None,
                    }
                });
                validate_input(&ui);
            }
        }
    });
    jl.on_right_edited({
        let w = w.clone();
        move |text| {
            let Some(ui) = w.upgrade() else { return };
            let text = text.to_string();
            if text.len() > EDIT_LIMIT {
                show_doc(&ui, Pane::Right, text);
            } else {
                ui.global::<JsonLab>()
                    .set_right_info(doc_info(&text).into());
                with_state(|s| {
                    s.right = Doc {
                        text: Arc::new(text),
                        viewer: None,
                    }
                });
            }
        }
    });
    macro_rules! on {
        ($setter:ident, |$ui:ident $(, $arg:ident)*| $body:expr) => {{
            let w = w.clone();
            jl.$setter(move |$($arg),*| {
                if let Some($ui) = w.upgrade() {
                    $body
                }
            });
        }};
    }
    on!(on_run_action, |ui, i| run_action(&ui, i));
    on!(on_run_query, |ui| run_query(&ui, true));
    on!(on_query_edited, |ui| run_query(&ui, false));
    on!(on_run_diff, |ui| run_diff(&ui));
    on!(on_open_input, |ui| open_file(&ui, Pane::Input));
    on!(on_open_right, |ui| open_file(&ui, Pane::Right));
    on!(on_clear_input, |ui| {
        clear_error(&ui);
        show_doc(&ui, Pane::Input, String::new());
    });
    on!(on_save_output, |ui| save_output(&ui));
    on!(on_copy_output, |ui| copy_output(&ui));
    on!(on_output_to_input, |ui| {
        let out = with_state(|s| s.output.clone());
        clear_error(&ui);
        show_doc(&ui, Pane::Input, out.as_str().to_string());
    });
    on!(on_locate_error, |ui| locate_error(&ui));
    on!(on_dismiss_error, |ui| clear_error(&ui));
    on!(on_find_next, |ui| find_next(&ui));
    on!(on_sort_table, |ui, which, col, asc| sort_table(
        &ui, which, col, asc
    ));

    with_state(|s| s.output_ext = "json");
}

/// Loads `input` and runs `action` synchronously. Used by the headless
/// screenshot example, which has no event loop for worker results.
#[doc(hidden)]
pub fn load_for_snapshot(ui: &AppWindow, input: &str, action: Option<Action>) {
    show_doc(ui, Pane::Input, input.to_string());
    if let Some(a) = action {
        match actions::run(a, input) {
            Ok(out) => show_output(
                ui,
                &format!("OUTPUT · {}", a.label().to_uppercase()),
                out,
                a.output_extension(),
            ),
            Err(e) => show_error(ui, Pane::Input, &e, input),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_info() {
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(2048), "2.0 KB");
        assert_eq!(human_size(5 * 1024 * 1024), "5.0 MB");
        assert_eq!(doc_info(""), "Empty");
        assert_eq!(doc_info("{}"), "2 B · 1 line");
        assert_eq!(doc_info("a\nb\n"), "4 B · 2 lines");
    }

    #[test]
    fn char_positions_map_to_bytes() {
        assert_eq!(char_to_byte("aé{", 2), 3);
        assert_eq!(char_to_byte("abc", 10), 3);
    }

    #[test]
    fn long_cells_are_shortened() {
        let s = shorten("x".repeat(CELL_CHARS + 10));
        assert_eq!(s.chars().count(), CELL_CHARS + 1);
        assert!(s.ends_with('…'));
    }

    #[test]
    fn diff_summary_reads_plainly() {
        let items = actions::diff_texts(r#"{"a":1,"b":2}"#, r#"{"a":2,"c":3}"#).unwrap();
        assert_eq!(
            describe_diff(&items),
            "3 differences: 1 added, 1 removed, 1 changed."
        );
        assert!(describe_diff(&[]).starts_with("No differences"));
    }

    #[test]
    fn reading_files_strips_bom_and_rejects_binary() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.json");
        std::fs::write(&p, "\u{feff}{\"a\":1}").unwrap();
        assert_eq!(read_text_file(&p).unwrap(), "{\"a\":1}");
        std::fs::write(&p, [0xff, 0xfe, 0x00]).unwrap();
        assert!(read_text_file(&p).unwrap_err().contains("UTF-8"));
    }
}
