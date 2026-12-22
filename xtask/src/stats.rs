//! `cargo xtask stats`: tests and lines of Rust per crate.

use std::path::Path;

#[derive(Default, Clone, Copy)]
struct Counts {
    files: usize,
    lines: usize,
    tests: usize,
    proptests: usize,
}

fn walk(dir: &Path, c: &mut Counts) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        let name = e.file_name();
        let name = name.to_string_lossy();
        if p.is_dir() {
            // Nested fuzz workspaces and build output are not part of the crate.
            if name != "target" && name != "fuzz" && name != "vendor" && !name.starts_with('.') {
                walk(&p, c);
            }
        } else if name.ends_with(".rs")
            && let Ok(s) = std::fs::read_to_string(&p)
        {
            c.files += 1;
            c.lines += s.lines().count();
            let (t, pt) = count_tests(&s);
            c.tests += t;
            c.proptests += pt;
        }
    }
}

/// `#[test]` attributes and `proptest!` blocks (each block may hold many
/// property tests, and macro-generated tests are only counted once — use
/// `--exact` for harness-accurate numbers).
fn count_tests(src: &str) -> (usize, usize) {
    let mut tests = 0;
    let mut props = 0;
    for line in src.lines() {
        let t = line.trim_start();
        if t.starts_with("//") {
            continue;
        }
        tests += t.matches("#[test]").count();
        if t.starts_with("proptest!") {
            props += 1;
        }
    }
    (tests, props)
}

fn exact_tests(pkg: &str) -> Option<usize> {
    let out = crate::cargo().args(["test", "-q", "-p", pkg, "--", "--list"]).output().ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).lines().filter(|l| l.ends_with(": test")).count())
}

struct Row {
    name: String,
    counts: Counts,
    exact: Option<usize>,
}

fn collect(exact: bool) -> Result<(Vec<Row>, Counts), String> {
    let meta = crate::metadata()?;
    let mut rows = Vec::new();
    let mut total = Counts::default();
    for p in meta["packages"].as_array().into_iter().flatten() {
        let name = p["name"].as_str().unwrap_or("?").to_owned();
        let Some(dir) = p["manifest_path"].as_str().and_then(|m| Path::new(m).parent().map(Path::to_path_buf)) else {
            continue;
        };
        let mut c = Counts::default();
        walk(&dir, &mut c);
        total.files += c.files;
        total.lines += c.lines;
        total.tests += c.tests;
        total.proptests += c.proptests;
        let harness = if exact { exact_tests(&name) } else { None };
        rows.push(Row { name, counts: c, exact: harness });
    }
    rows.sort_by(|a, b| a.name.cmp(&b.name));
    Ok((rows, total))
}

pub fn run(_root: &Path, exact: bool) -> Result<(), String> {
    let (rows, total) = collect(exact)?;
    let exact_col = if exact { format!(" {:>8}", "harness") } else { String::new() };
    println!("{:<26} {:>6} {:>8} {:>7} {:>10}{exact_col}", "crate", "files", "lines", "#[test]", "proptest!");
    println!("{}", "-".repeat(62 + if exact { 9 } else { 0 }));
    let mut total_exact = 0;
    for row in &rows {
        let c = row.counts;
        let ex_s = match (exact, row.exact) {
            (false, _) => String::new(),
            (true, Some(n)) => {
                total_exact += n;
                format!(" {n:>8}")
            }
            (true, None) => format!(" {:>8}", "error"),
        };
        println!("{:<26} {:>6} {:>8} {:>7} {:>10}{ex_s}", row.name, c.files, c.lines, c.tests, c.proptests);
    }
    println!("{}", "-".repeat(62 + if exact { 9 } else { 0 }));
    let ex_s = if exact { format!(" {total_exact:>8}") } else { String::new() };
    println!("{:<26} {:>6} {:>8} {:>7} {:>10}{ex_s}", "TOTAL", total.files, total.lines, total.tests, total.proptests);
    if !exact {
        println!("\n(#[test] counts source attributes; macro-generated tests count once. Use --exact for harness counts.)");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{collect, count_tests};

    #[test]
    fn counts_attributes_and_proptest_blocks() {
        let src = "#[test]\nfn a() {}\n// #[test] commented\n    #[test]\nfn b() {}\nproptest! {\n}\n";
        assert_eq!(count_tests(src), (2, 1));
    }

    fn thousands(n: usize) -> String {
        let digits = n.to_string();
        let mut out = String::new();
        for (i, c) in digits.chars().enumerate() {
            if i > 0 && (digits.len() - i).is_multiple_of(3) {
                out.push(',');
            }
            out.push(c);
        }
        out
    }

    /// The headline tables in ROADMAP.md and docs/target-app-parity.md are what
    /// `cargo xtask parity` and `cargo xtask stats` measure.
    #[test]
    fn status_document_headlines_match_the_code() {
        let root = crate::root();
        let parity = crate::parity::markdown().expect("quill-cli parity --markdown");
        let header = parity.lines().find(|l| l.starts_with("**")).expect("the parity headline");
        let rest = header.strip_prefix("**").and_then(|s| s.strip_suffix(".**")).expect("the parity headline format");
        let (live, rest) = rest.split_once(" of ").expect("live of total");
        let (total, rest) = rest.split_once(' ').expect("total");
        let (_, pct) = rest.split_once('(').expect("percent");
        let pct = pct.strip_suffix("%)").expect("a percent");
        let catalog = format!("**{live} / {total} ({pct}%)**");
        let checklist = std::fs::read_to_string(root.join("docs/parity-checklist.md")).expect("docs/parity-checklist.md");
        assert_eq!(checklist, parity, "docs/parity-checklist.md is stale; run `cargo xtask parity`");
        let (rows, counts) = collect(false).expect("cargo xtask stats totals");
        let packages = rows.len();
        let tests = thousands(counts.tests);
        // `count_tests` counts literal `#[test]` text too, so build the needle attribute in parts.
        let test_attr = concat!("#[", "test]");
        let props = counts.proptests;
        let lines = thousands(counts.lines);
        let roadmap = std::fs::read_to_string(root.join("ROADMAP.md")).expect("ROADMAP.md");
        let target = std::fs::read_to_string(root.join("docs/target-app-parity.md")).expect("docs/target-app-parity.md");
        let status = target.lines().find(|l| l.starts_with("> **Last reviewed:**")).expect("docs/target-app-parity.md status line");
        let checks = [
            (
                "ROADMAP.md",
                roadmap.as_str(),
                vec![
                    catalog.clone(),
                    format!("**{tests} `{test_attr}` functions + {props} property blocks**"),
                    format!("**{lines} lines of Rust** in {packages} workspace packages"),
                ],
            ),
            (
                "docs/target-app-parity.md",
                target.as_str(),
                vec![
                    catalog,
                    format!("**{tests} `{test_attr}` functions + {props} `proptest!` blocks**"),
                    format!("**{lines} lines of Rust in {packages} workspace packages**"),
                ],
            ),
            (
                "docs/target-app-parity.md status line",
                status,
                vec![format!("{live}/{total} catalog"), format!("{tests} tests"), format!("{lines} lines")],
            ),
        ];
        for (name, doc, needles) in checks {
            for needle in needles {
                assert!(doc.contains(&needle), "{name} lacks {needle:?}; update it from `cargo xtask parity` and `cargo xtask stats`");
            }
        }
    }
}
