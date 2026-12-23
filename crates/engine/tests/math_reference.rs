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
    assert!(expected.iter().any(|needle| actual.contains(needle)), "expected one of {expected:?}, got \"{actual}\"");
}

#[test]
fn arithmetic_reference_cases() {
    let mut session = session_with("2 + 3 * 4");
    assert_eq!(run(&mut session, "math.beregn"), "2 + 3 * 4 = 14");
}

#[test]
#[ignore]
fn exact_and_decimal_reference_cases() {
    let mut exact = session_with("1/3");
    let out = run(&mut exact, "math.beregn");
    assert!(out.contains("1/3"), "expected the exact fraction, got {out:?}");

    let mut decimal = session_with("1/3");
    decimal.run("math.decimal", &json!({})).expect("decimal mode");
    let out = run(&mut decimal, "math.beregn");
    assert!(out.contains("0.333"), "expected a decimal answer, got {out:?}");
}

#[test]
#[ignore]
fn school_algebra_reference_cases() {
    let mut session = session_with("3x + 2(x+1)");
    let out = run(&mut session, "math.simplify");
    assert_contains_one_of(&out, &["5⋅x", "5*x"]);
    assert!(out.contains("+ 2") || out.ends_with("2"), "expected 5x+2, got {out:?}");
}

#[test]
#[ignore]
fn function_definition_reference_cases() {
    let mut session = Session::new(doc::Document::new());
    session.run("math.define", &json!({"name": "f(x)", "value": "x^2-4x+3"})).expect("define f(x)");
    session.run("text.insert", &json!({"text": "f(2)", "raw": true})).expect("insert call");
    session.run("select.all", &json!({})).expect("select call");
    let out = run(&mut session, "math.beregn");
    assert!(out.contains("-1"), "f(2) should be -1, got {out:?}");

    let mut roots = session_with("x^2 - 4x + 3 = 0");
    let out = run(&mut roots, "math.isoler");
    assert!(out.contains("= 1") || out.contains("=1"), "expected root 1, got {out:?}");
    assert!(out.contains("= 3") || out.contains("=3"), "expected root 3, got {out:?}");
}

#[test]
#[ignore]
fn trigonometric_decimal_reference_cases() {
    let mut session = session_with("sin(1,5)");
    let out = run(&mut session, "math.numeric");
    assert!(out.contains("0.997"), "sin(1.5) should be about 0.9975, got {out:?}");

    let mut exact = session_with("sin(3/2)");
    let out = run(&mut exact, "math.beregn");
    assert_contains_one_of(&out, &["sin(3/2)"]);
}

#[test]
#[ignore]
fn equation_reference_cases() {
    let mut session = session_with("x^2 - 4 = 0");
    assert_contains_one_of(&run(&mut session, "math.isoler"), &["x = -2", "x=-2"]);
    let mut session = session_with("x^2 = 9");
    let out = run(&mut session, "math.isoler");
    assert!(out.contains("x = -3") || out.contains("x=-3"), "expected -3, got {out:?}");
    assert!(out.contains("x = 3") || out.contains("x=3"), "expected 3, got {out:?}");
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

    let mut session = session_with("sin(x)");
    assert_contains_one_of(&run(&mut session, "math.diff"), &["cos(x)"]);

    let mut session = session_with("x^2");
    assert_contains_one_of(&run(&mut session, "math.integrate"), &["x^3/3"]);

    let mut session = session_with("diff(sin(x),x)");
    assert_contains_one_of(&run(&mut session, "math.beregn"), &["cos(x)"]);

    let mut session = session_with("integrate(x^2,x)");
    assert_contains_one_of(&run(&mut session, "math.beregn"), &["x^3/3"]);
}

#[test]
#[ignore]
fn statistics_reference_cases() {
    // Plain numeric lists use the local statistics module; symbolic input
    // still falls back to Maxima. Marked ignored with the rest of the suite,
    // while the normal unit test `middel_plain_numbers_need_no_maxima` covers
    // the local path without Maxima.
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
