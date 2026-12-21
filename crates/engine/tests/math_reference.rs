use serde_json::json;
use wordcraft_engine::{Session, doc};

fn session_with(text: &str) -> Session {
    let mut session = Session::new(doc::Document::new());
    session.run("text.insert", &json!({"text": text, "raw": true})).expect("insert reference input");
    session.run("select.all", &json!({})).expect("select reference input");
    session
}

fn text(session: &Session) -> String {
    session.doc.plain_text(doc::StoryRef::Body)
}

fn run(session: &mut Session, command: &str) -> String {
    session.run(command, &json!({})).unwrap_or_else(|error| panic!("{command}: {error}"));
    text(session)
}

fn assert_contains_one_of(actual: &str, expected: &[&str]) {
    assert!(expected.iter().any(|needle| actual.contains(needle)), "expected one of {expected:?}, got {actual}");
}

#[test]
#[ignore]
fn arithmetic_reference_cases() {
    let mut session = session_with("2 + 3 * 4");
    assert_eq!(run(&mut session, "math.beregn"), "2 + 3 * 4 = 14");
}

#[test]
#[ignore]
fn equation_reference_cases() {
    let mut session = session_with("x^2 - 4 = 0");
    assert_contains_one_of(&run(&mut session, "math.isoler"), &["x = -2", "x=-2"]);
}

#[test]
#[ignore]
fn inequality_reference_cases() {
    let mut session = session_with("x^2 - 4 > 0");
    assert_contains_one_of(&run(&mut session, "math.isoler"), &["x < -2", "x > 2", "union"]);
}

#[test]
#[ignore]
fn calculus_reference_cases() {
    let mut session = session_with("x^3");
    assert_contains_one_of(&run(&mut session, "math.diff"), &["3⋅x^2", "3*x^2"]);
}

#[test]
fn statistics_reference_cases() {
    // `load(descriptive)` returns the package path instead of true, so a
    // Maxima batch that assigns the mean to `MC_RES` and prints it loses
    // the value. Ask Maxima for the string directly.
    let mut session = session_with("[1, 2, 3, 4]");
    let out = run(&mut session, "math.middel");
    assert!(out.contains("2.5") || out.contains("5/2"), "expected the mean 5/2, got {out:?}");
}

#[test]
#[ignore]
fn matrix_reference_cases() {
    let mut session = session_with("matrix([1, 2], [3, 4])");
    assert_contains_one_of(&run(&mut session, "math.determinant"), &["-2"]);
}

#[test]
#[ignore]
fn vector_reference_cases() {
    let mut session = session_with("[3, 4]");
    assert_contains_one_of(&run(&mut session, "math.numeric"), &["[3,4]", "[3, 4]"]);
}

#[test]
#[ignore]
fn unit_reference_cases() {
    let mut session = session_with("5 km/h to m/s");
    assert_contains_one_of(&run(&mut session, "math.enhed"), &["25/18", "1.388"]);
}

#[test]
#[ignore]
fn graph_reference_cases() {
    let mut session = session_with("x^2, -2, 2");
    session.run("math.graf", &json!({})).expect("graph reference case");
    assert!(!session.doc.media.is_empty(), "graph did not insert media");
}
