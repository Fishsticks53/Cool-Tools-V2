//! A small line diff (longest common subsequence) for the review screen.
//! Instruction files are short; bigger inputs fall back to a summary.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tag {
    Same,
    Added,
    Removed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub tag: Tag,
    pub text: String,
}

/// Above this many lines on either side, no line-by-line diff is made.
pub const MAX_LINES: usize = 4000;

/// Returns the line diff, or `None` when the inputs are too large.
pub fn lines(old: &str, new: &str) -> Option<Vec<Line>> {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    if a.len() > MAX_LINES || b.len() > MAX_LINES {
        return None;
    }
    // Trim the common prefix and suffix first; the middle is usually small.
    let pre = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let suf = a[pre..]
        .iter()
        .rev()
        .zip(b[pre..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let am = &a[pre..a.len() - suf];
    let bm = &b[pre..b.len() - suf];
    let (n, m) = (am.len(), bm.len());
    let mut dp = vec![0u32; (n + 1) * (m + 1)];
    let idx = |i: usize, j: usize| i * (m + 1) + j;
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[idx(i, j)] = if am[i] == bm[j] {
                dp[idx(i + 1, j + 1)] + 1
            } else {
                dp[idx(i + 1, j)].max(dp[idx(i, j + 1)])
            };
        }
    }
    let mut out: Vec<Line> = a[..pre]
        .iter()
        .map(|t| Line {
            tag: Tag::Same,
            text: t.to_string(),
        })
        .collect();
    let (mut i, mut j) = (0, 0);
    while i < n || j < m {
        if i < n && j < m && am[i] == bm[j] {
            out.push(Line {
                tag: Tag::Same,
                text: am[i].to_string(),
            });
            i += 1;
            j += 1;
        } else if i < n && (j == m || dp[idx(i + 1, j)] >= dp[idx(i, j + 1)]) {
            // Removals first, so a replaced line reads "- old" then "+ new".
            out.push(Line {
                tag: Tag::Removed,
                text: am[i].to_string(),
            });
            i += 1;
        } else {
            out.push(Line {
                tag: Tag::Added,
                text: bm[j].to_string(),
            });
            j += 1;
        }
    }
    out.extend(a[a.len() - suf..].iter().map(|t| Line {
        tag: Tag::Same,
        text: t.to_string(),
    }));
    Some(out)
}

/// Counts of added and removed lines.
pub fn stats(d: &[Line]) -> (usize, usize) {
    (
        d.iter().filter(|l| l.tag == Tag::Added).count(),
        d.iter().filter(|l| l.tag == Tag::Removed).count(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(d: &[Line]) -> String {
        d.iter()
            .map(|l| {
                format!(
                    "{}{}",
                    match l.tag {
                        Tag::Same => ' ',
                        Tag::Added => '+',
                        Tag::Removed => '-',
                    },
                    l.text
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn simple_change() {
        let d = lines("a\nb\nc\n", "a\nB\nc\nd\n").unwrap();
        assert_eq!(render(&d), " a\n-b\n+B\n c\n+d");
        assert_eq!(stats(&d), (2, 1));
    }

    #[test]
    fn identical_and_empty() {
        assert!(
            lines("x\ny", "x\ny")
                .unwrap()
                .iter()
                .all(|l| l.tag == Tag::Same)
        );
        assert_eq!(render(&lines("", "new").unwrap()), "+new");
        assert_eq!(render(&lines("old", "").unwrap()), "-old");
    }

    #[test]
    fn too_large_is_none() {
        let big = "x\n".repeat(MAX_LINES + 1);
        assert!(lines(&big, "").is_none());
    }
}
