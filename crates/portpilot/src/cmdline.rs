//! Splits a Windows command line into arguments with the usual rules
//! (backslashes before a quote, doubled quotes), for project attribution.

pub fn split(line: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut in_arg = false;
    let mut quoted = false;
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '\\' => {
                let start = i;
                while i < chars.len() && chars[i] == '\\' {
                    i += 1;
                }
                let n = i - start;
                if i < chars.len() && chars[i] == '"' {
                    cur.extend(std::iter::repeat_n('\\', n / 2));
                    if n % 2 == 1 {
                        cur.push('"');
                        i += 1;
                    }
                } else {
                    cur.extend(std::iter::repeat_n('\\', n));
                }
                in_arg = true;
                continue;
            }
            '"' => {
                if quoted && chars.get(i + 1) == Some(&'"') {
                    cur.push('"');
                    i += 1;
                } else {
                    quoted = !quoted;
                }
                in_arg = true;
            }
            ' ' | '\t' if !quoted => {
                if in_arg {
                    args.push(std::mem::take(&mut cur));
                    in_arg = false;
                }
            }
            _ => {
                cur.push(c);
                in_arg = true;
            }
        }
        i += 1;
    }
    if in_arg {
        args.push(cur);
    }
    args
}

#[cfg(test)]
mod tests {
    use super::split;

    #[test]
    fn splits_like_windows() {
        assert_eq!(
            split(r#""C:\Program Files\nodejs\node.exe" server.js --port 3000"#),
            [
                "C:\\Program Files\\nodejs\\node.exe",
                "server.js",
                "--port",
                "3000"
            ]
        );
        assert_eq!(split(r#"a\\b "c d" "e\"f""#), ["a\\\\b", "c d", "e\"f"]);
        assert_eq!(split(r#"x "C:\dir\\" y"#), ["x", "C:\\dir\\", "y"]);
        assert_eq!(split("  one   two "), ["one", "two"]);
        assert_eq!(split(r#""""#), [""]);
        assert!(split("").is_empty());
    }
}
