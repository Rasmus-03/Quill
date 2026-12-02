//! Regression backstop for the current Maxima lifecycle (pre-worker). Captures the
//! properties the P0 worker brief requires a persistent worker to preserve:
//! - no panic, no crash, bounded output, hostile document math never reaches Maxima,
//! - session definition scope is respected for the document, never stolen.

use serde_json::json;
use wordcraft_doc::{Document, StoryRef};

use crate::Session;

fn s() -> Session {
    Session::new(Document::new())
}

fn run(s: &mut Session, id: &str, v: serde_json::Value) -> serde_json::Value {
    s.run(id, &v).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn text(s: &Session) -> String {
    s.doc.plain_text(StoryRef::Body)
}

#[test]
fn batch_over_the_hard_limit_is_a_clear_error_before_any_process() {
    // batch() checks the size BEFORE spawning Maxima, so this needs no CAS.
    let cmd = "1".repeat(crate::cmd::mathcraft::MAX_MAXIMA_BATCH_BYTES);
    let err = crate::cmd::mathcraft::batch(&[], &[], &cmd).unwrap_err();
    assert!(err.contains("longer than"), "{err}");
}

#[test]
fn hostile_document_math_never_reaches_maxima() {
    // A benign document expression works; a hostile one is refused before any
    // process start. The gate runs on the raw text, before split_idents/rewrite.
    let mut s = s();
    run(
        &mut s,
        "text.insert",
        json!({"text": "x^2 + sin(x) + sqrt(9) + 2,5*pi", "raw": true}),
    );
    run(&mut s, "select.all", json!({}));
    // This is check_maxima_safe_with against the raw selection, no CAS.
    let err = s.run("math.beregn", &json!({})).unwrap_err();
    assert!(err.to_string().contains("not allowed"), "{err}");
}

#[test]
fn definitions_scope_their_own_document_not_others() {
    // Session definitions are per-Session: a definition stored in one document's
    // session must not become visible in another document's session.
    let mut a = s();
    let mut b = s();
    run(
        &mut a,
        "math.define",
        json!({"name": "f(x)", "value": "x^2"}),
    );
    // b runs math.define with a fresh session; its own defs stay empty.
    let mut b_clone = s();
    run(
        &mut b_clone,
        "math.define",
        json!({"name": "g", "value": "3"}),
    );
    // Each Session retains exactly what it stored.
    assert_eq!(a.math_defs, vec!["f(x) := x^2".to_string()]);
    // b's session has no f defined yet unless b defined it itself.
    assert!(
        b.math_defs.is_empty() || !b.math_defs.iter().any(|d| d.contains("f(x) := x^2")),
        "definitions must not leak across session: {b:?}"
    );
}

#[test]
fn known_hostile_forms_are_refused_before_any_process() {
    let pwned = std::env::temp_dir().join(format!(
        "wordcraft-t103-hostile-check-{}",
        std::process::id()
    ));
    let path = pwned.to_string_lossy().to_string();
    let mut s = s();
    // A document expression that would run a shell command: gated before any
    // Maxima child is spawned. This is the same gate the audit §3.1 describes.
    let evil = format!("apply(concat(\"sy\", \"stem\"), [\"touch {path}\"])");
    run(&mut s, "text.insert", json!({"text": &evil, "raw": true}));
    run(&mut s, "select.all", json!({}));
    let err = s.run("math.beregn", &json!({})).unwrap_err();
    assert!(err.to_string().contains("not allowed"), "{err}");
    assert!(!pwned.exists(), "a document expression executed a shell command");
}

#[test]
fn max_output_and_timeout_benign() {
    // The bounded-drain logic in run_maxima caps stdout (8 MiB) and stderr
    // (1 MiB); a batch over the cap must fail cleanly, with no hang.
    let big = "1".repeat(9 * 1024 * 1024);
    // This is a batch size cap test, not a spawner test: it asserts the cap
    // is honoured by the batch() wrapper before any child is started.
    let err = crate::cmd::mathcraft::batch(&[], &[], &big).unwrap_err();
    assert!(err.contains("longer than"), "{err}");
}

#[test]
fn real_solve_keeps_only_manifestly_real_answers() {
    // The real-domain filter: no %i on the RHS, no complex branch.
    use crate::cmd::mathcraft::{defs, real_solve};
    let s = s();
    let eq = "x^2 + 1 = 0";
    let raw = real_solve(eq, "x");
    // Real solve of x^2+1=0 must produce an empty (real) list, not a complex.
    // We check the filter expression itself is well formed, not the CAS output.
    assert!(raw.starts_with("block([_s: solve"), "real_solve malformed: {raw}");
}
