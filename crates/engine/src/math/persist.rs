//! Persist math definitions and history with the document (phase 4).
//!
//! The values live in Word-compatible custom document properties
//! (`docProps/custom.xml`), chunked below Word's 255-character property
//! value limit, so they survive DOCX save/reopen and document switching
//! without touching global preferences.

use serde_json::Value;
use wordcraft_doc::Document;

use crate::Session;

const DEFS_PREFIX: &str = "QuillMathDefs_";
const HISTORY_PREFIX: &str = "QuillMathHistory_";
/// Characters per custom property. Zotero uses 255 as Word's limit; 200 keeps
/// each chunk safely below it even with UTF-8 content.
const CHUNK: usize = 200;

/// Index of a property belonging to `prefix`, or `None` for other properties.
fn chunk_index(name: &str, prefix: &str) -> Option<usize> {
    let n = name.strip_prefix(prefix)?.parse::<usize>().ok()?;
    (n >= 1).then_some(n)
}

/// Existing chunk properties for `prefix`, sorted by index.
fn existing_chunks(doc: &Document, prefix: &str) -> Vec<(usize, String, String)> {
    let mut out: Vec<(usize, String, String)> = doc
        .custom_props
        .iter()
        .filter_map(|p| chunk_index(&p.name, prefix).map(|i| (i, p.name.clone(), p.value.clone())))
        .collect();
    out.sort_by_key(|(i, _, _)| *i);
    out
}

fn load_list(doc: &Document, prefix: &str) -> Vec<String> {
    let mut joined = String::new();
    let chunks = existing_chunks(doc, prefix);
    for (expected, (index, _, value)) in chunks.into_iter().enumerate() {
        if index != expected + 1 {
            break;
        }
        joined.push_str(&value);
    }
    if joined.is_empty() {
        return Vec::new();
    }
    match serde_json::from_str::<Value>(&joined) {
        Ok(Value::Array(items)) => items.into_iter().filter_map(|v| v.as_str().map(str::to_string)).collect(),
        _ => Vec::new(),
    }
}

fn store_list(doc: &mut Document, prefix: &str, items: &[String]) -> bool {
    let before: Vec<(usize, String)> = existing_chunks(doc, prefix).into_iter().map(|(i, _, v)| (i, v)).collect();
    let chunks: Vec<String> = if items.is_empty() {
        Vec::new()
    } else {
        let json = serde_json::to_string(items).unwrap_or_else(|_| "[]".to_string());
        json.chars()
            .collect::<Vec<char>>()
            .chunks(CHUNK)
            .map(|c| c.iter().collect::<String>())
            .collect()
    };
    let after: Vec<(usize, String)> = chunks.iter().enumerate().map(|(i, c)| (i + 1, c.clone())).collect();
    if before == after {
        return false;
    }
    let existing = existing_chunks(doc, prefix);
    for (_, name, _) in &existing {
        doc.remove_custom_prop(name);
    }
    for (i, value) in &after {
        doc.set_custom_prop(&format!("{prefix}{i}"), value);
    }
    true
}

pub(crate) fn load_math_defs(doc: &Document) -> Vec<String> {
    load_list(doc, DEFS_PREFIX)
}

pub(crate) fn load_math_history(doc: &Document) -> Vec<String> {
    load_list(doc, HISTORY_PREFIX)
}

/// Write the session's math state into the document's custom properties.
/// Returns whether anything changed; callers mark the document dirty then.
pub(crate) fn sync_math_state(s: &mut Session) -> bool {
    let defs_changed = store_list(&mut s.doc, DEFS_PREFIX, &s.math_defs);
    let history_changed = store_list(&mut s.doc, HISTORY_PREFIX, &s.math_history);
    defs_changed || history_changed
}

/// Store arbitrary lists (used by tests for chunking and clearing).
#[cfg(test)]
pub(crate) fn store_for_test(doc: &mut Document, defs: &[String], history: &[String]) {
    store_list(doc, DEFS_PREFIX, defs);
    store_list(doc, HISTORY_PREFIX, history);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn session_with(doc: Document) -> Session {
        Session::new(doc)
    }

    fn select_all(s: &mut Session, text: &str) {
        s.run("text.insert", &json!({"text": text, "raw": true})).expect("insert");
        s.run("select.all", &json!({})).expect("select all");
    }

    #[test]
    fn definitions_and_history_persist_in_docx_and_isolate_documents() {
        let mut s = session_with(Document::new());
        select_all(&mut s, "f(x) := x^2");
        s.run("math.define", &json!({})).expect("define works");
        assert_eq!(s.math_defs, vec!["f(x) := x^2".to_string()]);
        // Simulate history from a calculation (no Maxima needed here).
        crate::math::history::push_math_history(&mut s, "2^3 = 8");
        assert!(s.doc.custom_prop("QuillMathDefs_1").is_some());
        assert!(s.doc.custom_prop("QuillMathHistory_1").is_some());

        // Save as DOCX and reopen: definitions and history come back.
        let bytes = wordcraft_docx::write(&s.doc).expect("docx write");
        let reopened = wordcraft_docx::read(&bytes).expect("docx read");
        let loaded = Session::new(reopened);
        assert_eq!(loaded.math_defs, vec!["f(x) := x^2".to_string()]);
        assert_eq!(loaded.math_history, vec!["2^3 = 8".to_string()]);

        // Switching to a fresh document must not inherit the old math state.
        let mut switched = loaded;
        switched.set_document(Document::new());
        assert!(switched.math_defs.is_empty());
        assert!(switched.math_history.is_empty());
        assert!(switched.math_last.is_none());
        assert!(switched.doc.custom_prop("QuillMathDefs_1").is_none());

        // Defining in one document does not leak into another session's docs.
        let mut a = session_with(Document::new());
        select_all(&mut a, "g(t) := t+1");
        a.run("math.define", &json!({})).expect("define g");
        let b = session_with(Document::new());
        assert!(b.math_defs.is_empty());
        assert_eq!(a.math_defs, vec!["g(t) := t + 1".to_string()]);
    }

    #[test]
    fn long_lists_are_chunked_and_cleared_properly() {
        let mut doc = Document::new();
        let long = "f(x) := ".to_string() + &"x+".repeat(180) + "1";
        let defs = vec![long.clone(), "g(x) := x^2".to_string()];
        let history: Vec<String> = (0..30).map(|i| format!("{i} = {}", i * 2)).collect();
        store_for_test(&mut doc, &defs, &history);
        assert!(doc.custom_prop("QuillMathDefs_2").is_some(), "long definition needs several chunks");
        assert!(doc.custom_props.iter().filter(|p| p.name.starts_with(DEFS_PREFIX)).all(|p| p.value.chars().count() <= CHUNK));
        assert_eq!(load_math_defs(&doc), defs);
        assert_eq!(load_math_history(&doc), history);

        // Shrinking removes stale chunks; clearing removes every chunk.
        store_for_test(&mut doc, &["g(x) := x^2".to_string()], &[]);
        assert!(doc.custom_prop("QuillMathDefs_2").is_none());
        assert!(doc.custom_prop("QuillMathHistory_1").is_none());
        assert_eq!(load_math_defs(&doc), vec!["g(x) := x^2".to_string()]);
        assert!(load_math_history(&doc).is_empty());

        store_for_test(&mut doc, &[], &[]);
        assert!(doc.custom_props.iter().all(|p| !p.name.starts_with("QuillMath")));

        // Unrelated custom properties are untouched.
        doc.set_custom_prop("Other", "keep");
        store_for_test(&mut doc, &["f(x) := x".to_string()], &[]);
        assert_eq!(doc.custom_prop("Other"), Some("keep"));
    }

    #[test]
    fn undefine_and_history_update_the_document_props() {
        let mut s = session_with(Document::new());
        select_all(&mut s, "f(x) := x^2");
        s.run("math.define", &json!({})).expect("define");
        assert!(s.doc.custom_prop("QuillMathDefs_1").is_some());
        s.run("math.undefine", &json!({"name": "f(x)"})).expect("undefine");
        assert!(s.math_defs.is_empty());
        assert!(s.doc.custom_prop("QuillMathDefs_1").is_none());

        crate::math::history::push_math_history(&mut s, "1+1 = 2");
        assert!(s.doc.custom_prop("QuillMathHistory_1").is_some());
        let loaded = Session::new(wordcraft_docx::read(&wordcraft_docx::write(&s.doc).expect("write")).expect("read"));
        assert_eq!(loaded.math_history, vec!["1+1 = 2".to_string()]);
    }
}
