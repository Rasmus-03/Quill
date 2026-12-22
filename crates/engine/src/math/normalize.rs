pub(crate) fn normalize_unicode(expr: &str) -> String {
    let supmap = [
        ('\u{2070}', "0"),
        ('\u{00b9}', "1"),
        ('\u{00b2}', "2"),
        ('\u{00b3}', "3"),
        ('\u{2074}', "4"),
        ('\u{2075}', "5"),
        ('\u{2076}', "6"),
        ('\u{2077}', "7"),
        ('\u{2078}', "8"),
        ('\u{2079}', "9"),
    ];
    let c: Vec<char> = expr.chars().collect();
    let mut out = String::with_capacity(expr.len() + 16);
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        if ch == '\u{2212}' {
            out.push('-');
        } else if ch == '\u{00d7}' || ch == '\u{22c5}' {
            out.push('*');
        } else if ch == '\u{00f7}' {
            out.push('/');
        } else if ch == '\u{03c0}' {
            out.push_str("%pi");
        } else if ch == '\u{2264}' {
            out.push_str("<=");
        } else if ch == '\u{2265}' {
            out.push_str(">=");
        } else if ch == '\u{2260}' {
            out.push('#');
        } else if ch == '\u{221a}' || ch == '\u{221b}' || ch == '\u{221c}' {
            let (name, pw) = if ch == '\u{221a}' {
                ("sqrt", None)
            } else if ch == '\u{221b}' {
                ("", Some("(1/3)"))
            } else {
                ("", Some("(1/4)"))
            };
            if c.get(i + 1) == Some(&'(') {
                if let Some(pw) = pw {
                    let mut depth = 0usize;
                    let mut j = i + 1;
                    while j < c.len() {
                        if c[j] == '(' {
                            depth += 1;
                        } else if c[j] == ')' {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        j += 1;
                    }
                    let inner: String = c[i + 1..=j.min(c.len().saturating_sub(1))].iter().collect();
                    out.push_str(&format!("({inner})^{pw}"));
                    i = j.min(c.len().saturating_sub(1));
                } else {
                    out.push_str(name);
                }
            } else if let Some(n) = c.get(i + 1) {
                let mut j = i + 1;
                if n.is_ascii_digit() || *n == '.' {
                    while j < c.len() && (c[j].is_ascii_digit() || c[j] == '.') {
                        j += 1;
                    }
                } else {
                    j = i + 2;
                }
                let atom: String = c[i + 1..j].iter().collect();
                if let Some(pw) = pw {
                    out.push_str(&format!("({atom})^{pw}"));
                } else {
                    out.push_str(&format!("sqrt({atom})"));
                }
                i = j - 1;
            } else if pw.is_some() {
                out.push(ch);
            } else {
                out.push_str(name);
            }
        } else if ch == '\u{221e}' {
            out.push_str("inf");
        } else if ch == '\u{00b0}' {
            let mut k = out.len();
            let b = out.as_bytes();
            while k > 0 && b[k - 1] == b' ' {
                k -= 1;
            }
            let mut j = k;
            while j > 0 && (b[j - 1].is_ascii_digit() || b[j - 1] == b'.') {
                j -= 1;
            }
            if j < k {
                let num = out[j..k].to_string();
                out.truncate(j);
                out.push_str(&format!("({num}*%pi/180)"));
            } else {
                out.push(ch);
            }
        } else if supmap.iter().any(|(u, _)| *u == ch) {
            let mut digits = String::new();
            while i < c.len() {
                if let Some(n) = supmap.iter().find(|(u, _)| *u == c[i]).map(|(_, n)| *n) {
                    digits.push_str(n);
                    i += 1;
                } else {
                    break;
                }
            }
            out.push('^');
            out.push_str(&digits);
            continue;
        } else {
            out.push(ch);
        }
        i += 1;
    }
    out
}
