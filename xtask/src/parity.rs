//! `cargo xtask parity`: write docs/parity-checklist.md from the live command registry compared with the
//! word-processor feature catalog (via `quill-cli parity --markdown`).

use std::path::Path;

/// The markdown `quill-cli parity --markdown` prints, without writing the checklist.
pub(crate) fn markdown() -> Result<String, String> {
    let out = crate::cargo()
        .args(["run", "-q", "-p", "quill-cli", "--", "parity", "--markdown"])
        .output()
        .map_err(|e| format!("cargo run quill-cli: {e}"))?;
    if !out.status.success() {
        return Err(format!("quill-cli parity failed:\n{}", String::from_utf8_lossy(&out.stderr)));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

pub fn run(root: &Path) -> Result<(), String> {
    let md = markdown()?;
    let path = root.join("docs").join("parity-checklist.md");
    std::fs::write(&path, &md).map_err(|e| format!("{}: {e}", path.display()))?;
    if let Some(line) = md.lines().find(|l| l.starts_with("**")) {
        println!("{line}");
    }
    println!("wrote {}", path.display());
    Ok(())
}
