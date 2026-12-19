//! A virtualised line model for the read-only viewer. The text is split
//! once into row ranges; Slint asks only for the rows on screen, so a 5 MB
//! document costs one pass to index and a few dozen strings to draw.

use crate::ViewLine;
use slint::{Model, ModelNotify, ModelTracker, SharedString};
use std::cell::Cell;
use std::sync::Arc;

/// Lines longer than this many characters are shown as several rows, so a
/// minified one-line file still scrolls smoothly.
pub const CHUNK_CHARS: usize = 240;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Row {
    start: usize,
    end: usize,
    line: usize,
    first: bool,
}

pub struct LinesModel {
    text: Arc<String>,
    rows: Vec<Row>,
    line_count: usize,
    max_row_chars: usize,
    marked: Cell<Option<usize>>,
    notify: ModelNotify,
}

impl LinesModel {
    pub fn new(text: Arc<String>) -> Self {
        let rows = index_rows(&text);
        let line_count = rows.last().map_or(0, |r| r.line);
        let max_row_chars = rows
            .iter()
            .map(|r| {
                let s = &text[r.start..r.end];
                // Tabs are drawn as four spaces.
                s.chars().count() + 3 * s.matches('\t').count()
            })
            .max()
            .unwrap_or(0);
        Self {
            text,
            rows,
            line_count,
            max_row_chars,
            marked: Cell::new(None),
            notify: ModelNotify::default(),
        }
    }

    pub fn line_count(&self) -> usize {
        self.line_count
    }

    /// The widest row in characters (at most [`CHUNK_CHARS`] plus tabs).
    pub fn max_row_chars(&self) -> usize {
        self.max_row_chars
    }

    /// Characters needed for the widest line number.
    pub fn gutter_chars(&self) -> usize {
        self.line_count.max(1).to_string().len()
    }

    /// The first display row of 1-based line `line`.
    pub fn row_for_line(&self, line: usize) -> Option<usize> {
        let i = self.rows.partition_point(|r| r.line < line);
        (i < self.rows.len() && self.rows[i].line == line).then_some(i)
    }

    /// The display row that contains byte offset `offset`.
    pub fn row_for_offset(&self, offset: usize) -> Option<usize> {
        if self.rows.is_empty() {
            return None;
        }
        let i = self.rows.partition_point(|r| r.start <= offset);
        Some(i.saturating_sub(1))
    }

    /// Highlights one row (or none), updating only the affected rows.
    pub fn set_marked(&self, row: Option<usize>) {
        let old = self.marked.replace(row);
        if let Some(o) = old {
            self.notify.row_changed(o);
        }
        if let Some(n) = row {
            self.notify.row_changed(n);
        }
    }
}

fn index_rows(text: &str) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut pos = 0;
    for (index, raw) in text.split('\n').enumerate() {
        let line_no = index + 1;
        let line_start = pos;
        pos += raw.len() + 1;
        let content = raw.strip_suffix('\r').unwrap_or(raw);
        let line_end = line_start + content.len();
        if content.len() <= CHUNK_CHARS {
            rows.push(Row {
                start: line_start,
                end: line_end,
                line: line_no,
                first: true,
            });
            continue;
        }
        let mut start = line_start;
        let mut first = true;
        let mut count = 0;
        for (i, _) in content.char_indices() {
            if count == CHUNK_CHARS {
                rows.push(Row {
                    start,
                    end: line_start + i,
                    line: line_no,
                    first,
                });
                start = line_start + i;
                first = false;
                count = 0;
            }
            count += 1;
        }
        rows.push(Row {
            start,
            end: line_end,
            line: line_no,
            first,
        });
    }
    // A trailing newline doesn't make a visible extra line.
    if text.ends_with('\n') && rows.len() > 1 {
        rows.pop();
    }
    rows
}

impl Model for LinesModel {
    type Data = ViewLine;

    fn row_count(&self) -> usize {
        self.rows.len()
    }

    fn row_data(&self, row: usize) -> Option<ViewLine> {
        let r = self.rows.get(row)?;
        let slice = &self.text[r.start..r.end];
        let text: SharedString = if slice.contains('\t') {
            slice.replace('\t', "    ").into()
        } else {
            slice.into()
        };
        Some(ViewLine {
            num: if r.first {
                r.line.to_string().into()
            } else {
                SharedString::new()
            },
            text,
            marked: self.marked.get() == Some(row),
        })
    }

    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.notify
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(s: &str) -> LinesModel {
        LinesModel::new(Arc::new(s.to_string()))
    }

    #[test]
    fn splits_lines_and_numbers_them() {
        let m = model("a\r\nbb\n\nccc\n");
        assert_eq!(m.row_count(), 4);
        let rows: Vec<_> = (0..4).map(|i| m.row_data(i).unwrap()).collect();
        assert_eq!(rows[0].text, "a");
        assert_eq!(rows[1].num, "2");
        assert_eq!(rows[2].text, "");
        assert_eq!(rows[3].text, "ccc");
        assert_eq!(m.line_count(), 4);
    }

    #[test]
    fn long_lines_become_continuation_rows() {
        let line = "é".repeat(CHUNK_CHARS * 2 + 5);
        let m = model(&format!("x\n{line}\ny"));
        assert_eq!(m.row_count(), 1 + 3 + 1);
        assert_eq!(m.row_data(1).unwrap().num, "2");
        assert_eq!(m.row_data(2).unwrap().num, "");
        assert_eq!(m.row_data(3).unwrap().text.chars().count(), 5);
        assert_eq!(m.row_for_line(3), Some(4));
    }

    #[test]
    fn offsets_and_marks() {
        let m = model("one\ntwo\nthree");
        assert_eq!(m.row_for_offset(0), Some(0));
        assert_eq!(m.row_for_offset(5), Some(1));
        assert_eq!(m.row_for_offset(100), Some(2));
        m.set_marked(Some(1));
        assert!(m.row_data(1).unwrap().marked);
        m.set_marked(None);
        assert!(!m.row_data(1).unwrap().marked);
    }

    #[test]
    fn five_megabytes_index_quickly() {
        let mut s = String::new();
        while s.len() < 5_000_000 {
            s.push_str("  \"key\": \"some value that is fairly typical\",\n");
        }
        let start = std::time::Instant::now();
        let m = model(&s);
        assert!(m.row_count() > 100_000);
        assert!(start.elapsed().as_secs() < 5);
    }
}
