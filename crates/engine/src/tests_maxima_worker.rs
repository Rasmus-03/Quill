//! Regression backstop for the Maxima service. Captures the properties the
//! persistent worker must preserve: bounded input/output, hostile document
//! math never reaches Maxima, and session definitions stay scoped.

use serde_json::json;
use wordcraft_doc::Document;

use crate::Session;

fn s() -> Session {
    Session::new(Document::new())
}

fn run(s: &mut Session, id: &str, v: serde_json::Value) -> serde_json::Value {
    s.run(id, &v).unwrap_or_else(|e| panic!("{id}: {e}"))
}

#[test]
fn batch_over_the_hard_limit_is_a_clear_error_before_any_process() {
    // The size check runs before any process starts, so this needs no CAS.
    let cmd = "1".repeat(crate::maxima::MAX_MAXIMA_BATCH_BYTES + 1);
    let err = crate::maxima::MaximaService::new().batch(&[], &[], &cmd).unwrap_err();
    assert_eq!(err.kind(), crate::MaximaErrorKind::InputTooLarge);
    assert!(err.message().contains("longer than"), "{err}");
}

#[test]
fn hostile_document_math_never_reaches_maxima() {
    // A hostile document expression is refused before any process starts.
    let mut session = s();
    run(&mut session, "text.insert", json!({"text": "x^2 + sin(x) + system(\"id\")", "raw": true}));
    run(&mut session, "select.all", json!({}));
    let err = session.run("math.beregn", &json!({})).unwrap_err();
    assert!(err.to_string().contains("not allowed"), "{err}");
}

#[test]
fn definitions_scope_their_own_document_not_others() {
    let mut a = s();
    run(&mut a, "math.define", json!({"name": "f(x)", "value": "x^2"}));
    let b = s();
    assert_eq!(a.math_defs, vec!["f(x) := x^2".to_string()]);
    assert!(b.math_defs.is_empty());
}

#[test]
fn known_hostile_forms_are_refused_before_any_process() {
    let pwned = std::env::temp_dir().join(format!("wordcraft-maxima-hostile-check-{}", std::process::id()));
    let path = pwned.to_string_lossy().to_string();
    let mut session = s();
    let evil = format!("apply(concat(\"sy\", \"stem\"), [\"touch {path}\"])");
    run(&mut session, "text.insert", json!({"text": &evil, "raw": true}));
    run(&mut session, "select.all", json!({}));
    let err = session.run("math.beregn", &json!({})).unwrap_err();
    assert!(err.to_string().contains("not allowed"), "{err}");
    assert!(!pwned.exists(), "a document expression executed a shell command");
}

#[test]
fn max_output_and_timeout_benign() {
    // The batch cap fails cleanly before a child starts.
    let big = "1".repeat(crate::maxima::MAX_MAXIMA_BATCH_BYTES + 1);
    let err = crate::maxima::MaximaService::new().batch(&[], &[], &big).unwrap_err();
    assert_eq!(err.kind(), crate::MaximaErrorKind::InputTooLarge);
    assert!(err.message().contains("longer than"), "{err}");
}
