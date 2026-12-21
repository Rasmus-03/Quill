//! View tab and status bar: views, zoom, show/hide, panes.

use serde_json::{Value, json};
use wordcraft_layout::{NumeralMode, ViewMode};

use super::sel_result;
use crate::{CmdError, CmdResult, CommandSpec, Session};

fn toggle(s: &mut Session, v: &Value, f: fn(&mut crate::ViewState) -> &mut bool) -> CmdResult {
    // A missing value flips the switch; a value that is not a boolean is refused, so a wrong
    // type never silently flips the switch.
    let next = match v.get("value") {
        None => !*f(&mut s.view),
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(CmdError::Params("value must be true or false".into())),
    };
    *f(&mut s.view) = next;
    Ok(json!({"value": next}))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("view.marks", "Show/Hide ¶", "Home › Paragraph", |s, v| {
            let r = toggle(s, v, |x| &mut x.marks);
            s.relayout();
            r
        })
        .key("Mod+Shift+8 / Mod+8")
        .pure(),
        CommandSpec::new("view.printLayout", "Print Layout", "View › Views", |s, _| mode(s, ViewMode::Print, false)).key("Mod+Alt+P").pure(),
        CommandSpec::new("view.webLayout", "Web Layout", "View › Views", |s, _| mode(s, ViewMode::Web, false)).pure(),
        CommandSpec::new("view.draft", "Draft", "View › Views", |s, _| mode(s, ViewMode::Draft, false)).key("Mod+Alt+N").pure(),
        // The body as an outline of its headings, with the Outlining tab (`outline.*`).
        CommandSpec::new("view.outline", "Outline", "View › Views", |s, _| mode(s, ViewMode::Outline, false)).key("Mod+Alt+O").pure(),
        CommandSpec::new("view.readMode", "Read Mode", "View › Views", |s, _| mode(s, ViewMode::Print, true)).pure(),
        CommandSpec::new("view.readColumnWidth", "Reading Column Width", "Reading › Layout", read_column_width)
            .params(r#"{"value": "auto" | "narrow" | "medium" | "wide" | "page"}"#)
            .pure(),
        CommandSpec::new("view.readTextSize", "Reading Text Size", "Reading › Layout", read_text_size)
            .params(r#"{"value": percent (75–150)}"#)
            .pure(),
        CommandSpec::new("view.readLineSpacing", "Reading Line Spacing", "Reading › Layout", read_line_spacing)
            .params(r#"{"value": "document" | 1.0 | 1.25 | 1.5 | 2.0}"#)
            .pure(),
        // Print Layout: hide the white space (margins, headers, footers) between pages. Screen only.
        CommandSpec::new("view.hideWhiteSpace", "Hide White Space", "View › Show", |s, v| toggle(s, v, |x| &mut x.hide_white_space))
            .params(r#"{"value"?: bool}"#)
            .pure(),
        CommandSpec::new("view.focus", "Focus", "View › Immersive", |s, v| toggle(s, v, |x| &mut x.focus_mode)).pure(),
        CommandSpec::new("view.ruler", "Ruler", "View › Show", |s, v| toggle(s, v, |x| &mut x.ruler)).pure(),
        // The drawing grid over the page (screen only; never printed or exported).
        CommandSpec::new("view.gridlines", "Gridlines", "View › Show", |s, v| toggle(s, v, |x| &mut x.gridlines))
            .params(r#"{"value"?: bool}"#)
            .pure(),
        // Outlines of table cells (screen only; never printed or exported).
        CommandSpec::new("table.viewGridlines", "View Gridlines", "Table Layout › Table", |s, v| toggle(s, v, |x| &mut x.table_gridlines))
            .params(r#"{"value"?: bool}"#)
            .pure(),
        CommandSpec::new("view.navigationPane", "Navigation Pane", "View › Show", |s, v| toggle(s, v, |x| &mut x.nav_pane)).pure(),
        CommandSpec::new("view.zoom", "Zoom", "View › Zoom", zoom)
            .params(r#"{"value": percent (10-500) | "pageWidth" | "onePage" | "multiplePages"}"#)
            .pure(),
        CommandSpec::new("view.zoom100", "100%", "View › Zoom", |s, _| zoom(s, &json!({"value": 100}))).pure(),
        CommandSpec::new("view.zoomIn", "Zoom In", "View › Zoom", |s, _v| {
            let z = ((s.view.zoom * 10.0).round() / 10.0 + 0.1).min(5.0);
            zoom(s, &json!({"value": z * 100.0}))
        })
        .pure(),
        CommandSpec::new("view.zoomOut", "Zoom Out", "View › Zoom", |s, _v| {
            let z = ((s.view.zoom * 10.0).round() / 10.0 - 0.1).max(0.1);
            zoom(s, &json!({"value": z * 100.0}))
        })
        .pure(),
        CommandSpec::new("view.onePage", "One Page", "View › Zoom", |s, _| zoom(s, &json!({"value": "onePage"}))).pure(),
        CommandSpec::new("view.multiplePages", "Multiple Pages", "View › Zoom", |s, _| zoom(s, &json!({"value": "multiplePages"}))).pure(),
        CommandSpec::new("view.pageWidth", "Page Width", "View › Zoom", |s, _| zoom(s, &json!({"value": "pageWidth"}))).pure(),
        CommandSpec::new("view.darkMode", "Switch Modes", "View › Dark Mode", |s, v| toggle(s, v, |x| &mut x.dark_mode)).pure(),
        CommandSpec::new("view.stylesPane", "Styles Pane", "Home › Styles", |s, v| toggle(s, v, |x| &mut x.styles_pane)).pure(),
        CommandSpec::new("view.commentsPane", "Comments Pane", "Review › Comments", |s, v| toggle(s, v, |x| &mut x.comments_pane)).pure(),
        CommandSpec::new("view.accessibilityPane", "Accessibility Pane", "Review › Accessibility", |s, v| {
            toggle(s, v, |x| &mut x.accessibility_pane)
        })
        .params(r#"{"value"?: bool}"#)
        .pure(),
        CommandSpec::new("view.altTextPane", "Alt Text Pane", "Review › Accessibility", |s, v| toggle(s, v, |x| &mut x.alt_text_pane))
            .params(r#"{"value"?: bool}"#)
            .pure(),
        CommandSpec::new("view.newWindow", "New Window", "View › Window", |s, _v| {
            s.ui_requests.push(json!({"open": "newWindow"}));
            sel_result(s)
        })
        .pure(),
        CommandSpec::new("view.arrangeAll", "Arrange All", "View › Window", arrange_all).pure(),
        CommandSpec::new("view.sideBySide", "View Side by Side", "View › Window", side_by_side).params(r#"{"value"?: bool}"#).pure(),
        CommandSpec::new("view.syncScroll", "Synchronous Scrolling", "View › Window", sync_scroll).params(r#"{"value"?: bool}"#).pure(),
        CommandSpec::new("view.switchWindows", "Switch Windows", "View › Window", switch_windows).pure(),
        CommandSpec::new("view.split", "Split", "View › Window", |s, _v| {
            s.ui_requests.push(json!({"toggle": "split"}));
            sel_result(s)
        })
        .key("Mod+Alt+S")
        .pure(),
        CommandSpec::new("view.state", "View State", "View", |s, _| serde_json::to_value(&s.view).map_err(|e| CmdError::Failed(e.to_string())))
            .pure(),
        // Word › File › Options › Advanced › Numeral: how digits look on screen (display
        // only; the document text keeps the typed codepoints).
        CommandSpec::new("view.numeral", "Numerals", "File › Options › Advanced", |s, v| match v.get("value") {
            None => Ok(json!({"value": s.view.numeral})),
            Some(Value::String(name)) => {
                let Some(mode) = NumeralMode::parse(name) else {
                    return Err(CmdError::Params("numeral mode: arabic|hindi|context|system".into()));
                };
                s.view.numeral = mode;
                s.relayout();
                Ok(json!({"value": s.view.numeral}))
            }
            Some(_) => Err(CmdError::Params("numeral mode: arabic|hindi|context|system".into())),
        })
        .params(r#"{"value"?: "arabic|hindi|context|system"}"#)
        .pure(),
    ]
}

/// View Side by Side (View › Window): whether two copies of the document show next to each other.
/// The flag is the session's, so the ribbon and a programmatic call agree; without a second
/// window there is nothing to place, and the flag still records the intent.
fn side_by_side(s: &mut Session, v: &Value) -> CmdResult {
    toggle(s, v, |x| &mut x.side_by_side)
}

/// Switch Windows (View › Window): ask the app for the window list and the window to switch to.
/// The request carries every open window (index and path) and the current one, so the app can
/// show all of them and start on the right one. With one window it still asks: the list has one
/// entry, and picking it confirms the document.
fn switch_windows(s: &mut Session, _v: &Value) -> CmdResult {
    // This session holds one window (index 0), the open one; there is no window list yet.
    // Switch Windows then has nothing to switch to: with one window picking it changes nothing.
    let windows: Vec<Value> = if s.path.is_some() {
        vec![json!({"index": 0, "path": s.path.as_ref().map(|p| p.to_string_lossy().to_string()).unwrap_or_default(), "current": true})]
    } else {
        Vec::new()
    };
    s.ui_requests.push(json!({"open": "switchWindows", "windows": windows}));
    sel_result(s)
}

/// Synchronous Scrolling (View › Window): whether scrolling one pane scrolls the other. With one
/// window there is only one scroll bar, so this is a setting that is kept and shown, not a live
/// behaviour yet.
fn sync_scroll(s: &mut Session, v: &Value) -> CmdResult {
    toggle(s, v, |x| &mut x.synchronous_scrolling)
}

/// Arrange All (View › Window): put every open document side by side and scroll them together,
/// the way Word's Arrange All lays out its windows. With nothing open, or a window the session
/// does not know about, it says so instead of changing anything.
///
/// Native multi-window orchestration is not there yet: the session keeps one window, so Arrange
/// All records the layout it wanted and returns the windows it could arrange. The two flags on
/// the view (side-by-side and synchronous scrolling) are what the single window shows for them.
fn arrange_all(s: &mut Session, _v: &Value) -> CmdResult {
    let Some(first) = s.path.clone() else {
        return Err(CmdError::Params("Arrange All needs an open document".into()));
    };
    let count = s.view.window_count;
    let windows = (0..count)
        .map(|i| {
            let path = if i == 0 { first.to_string_lossy().to_string() } else { String::new() };
            json!({"index": i, "path": path})
        })
        .collect::<Vec<_>>();
    s.view.arrange_all = true;
    s.view.side_by_side = true;
    s.view.synchronous_scrolling = true;
    s.relayout();
    Ok(json!({"arranged": true, "windows": windows, "arrangedWindows": count}))
}

fn mode(s: &mut Session, m: ViewMode, read: bool) -> CmdResult {
    if read && !s.view.read_mode {
        // Reading controls are session-only, and reset on each entry to the view.
        s.view.read_column_width = None;
        s.view.read_zoom = 1.0;
        s.view.read_line_spacing = None;
    }
    s.view.mode = m;
    s.view.read_mode = read;
    s.relayout();
    Ok(json!({"mode": m, "readMode": read}))
}

fn read_column_width(s: &mut Session, v: &Value) -> CmdResult {
    let width = match v.get("value").and_then(Value::as_str) {
        Some("auto") => None,
        Some("narrow") => Some(180.0),
        Some("medium") => Some(240.0),
        Some("wide") => Some(350.0),
        Some("page") => Some(612.0),
        _ => return Err(CmdError::Params("column width must be auto, narrow, medium, wide, or page".into())),
    };
    s.view.read_column_width = width;
    Ok(json!({"width": width}))
}

fn read_text_size(s: &mut Session, v: &Value) -> CmdResult {
    let Some(pct) = v.get("value").and_then(Value::as_f64) else {
        return Err(CmdError::Params("reading text size must be a percentage".into()));
    };
    if !pct.is_finite() || !(75.0..=150.0).contains(&pct) {
        return Err(CmdError::Params("reading text size must be 75–150%".into()));
    }
    s.view.read_zoom = pct as f32 / 100.0;
    Ok(json!({"percent": pct}))
}

fn read_line_spacing(s: &mut Session, v: &Value) -> CmdResult {
    let value = v.get("value");
    let spacing = match value {
        Some(Value::String(s)) if s == "document" => None,
        Some(Value::Number(n)) if matches!(n.as_f64(), Some(1.0 | 1.25 | 1.5 | 2.0)) => n.as_f64().map(|n| n as f32),
        _ => return Err(CmdError::Params("reading line spacing must be document, 1, 1.25, 1.5, or 2".into())),
    };
    s.view.read_line_spacing = spacing;
    Ok(json!({"spacing": spacing}))
}

fn zoom(s: &mut Session, v: &Value) -> CmdResult {
    match v.get("value") {
        Some(Value::String(f)) if ["pageWidth", "onePage", "multiplePages", "textWidth"].contains(&f.as_str()) => {
            s.view.fit = f.clone();
            s.view.multi_page = f == "multiplePages";
            s.view.single_column = f == "onePage" || f == "pageWidth";
        }
        Some(x) => {
            let pct = x.as_f64().ok_or_else(|| CmdError::Params("zoom percent or fit mode".into()))? as f32;
            if !(10.0..=500.0).contains(&pct) {
                return Err(CmdError::Params("zoom must be 10–500%".into()));
            }
            s.view.zoom = pct / 100.0;
            s.view.fit.clear();
            s.view.multi_page = false;
        }
        None => {
            s.ui_requests.push(json!({"open": "zoom"}));
        }
    }
    Ok(json!({"zoom": s.view.zoom, "fit": s.view.fit}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use wordcraft_doc::Document;

    #[test]
    fn window_view_commands_update_state() {
        let mut s = Session::new(Document::new());
        let _dir = scratch("commands");
        // The two switches are toggles: a missing value turns the switch on, an explicit one sets it.
        let r = s.run("view.sideBySide", &json!({})).unwrap();
        assert_eq!(r["value"], true, "no value turns Side by Side on");
        assert!(s.view.side_by_side, "and the session holds it: {r}");
        // An explicit on keeps it on; the value in the reply is what the app shows.
        assert_eq!(s.run("view.sideBySide", &json!({"value": true})).unwrap()["value"], true);
        assert_eq!(s.run("view.sideBySide", &json!({"value": false})).unwrap()["value"], false);
        assert!(!s.view.side_by_side, "and the session holds what the command set");
        let r = s.run("view.syncScroll", &json!({})).unwrap();
        assert_eq!(r["value"], true, "no value turns Synchronous Scrolling on");
        assert!(s.view.synchronous_scrolling, "and the session holds it: {r}");
        assert_eq!(s.run("view.syncScroll", &json!({"value": true})).unwrap()["value"], true);
        assert_eq!(s.run("view.syncScroll", &json!({"value": false})).unwrap()["value"], false);
        assert!(!s.view.synchronous_scrolling, "and the session holds what the command set");
        // The state is what the ribbon reads: both switches show pressed after Arrange All.
        // An untitled blank document is not a window to arrange, like Word: arrange needs a
        // document that was opened or saved.
        assert!(s.run("view.arrangeAll", &json!({})).is_err());
        assert!(!s.view.arrange_all, "a refused Arrange All changes nothing");
        let dir = scratch("arrangeAll");
        let path = dir.path().join("side-by-side.docx");
        let saved = s.run("file.saveAs", &json!({"path": path.to_string_lossy()})).unwrap();
        assert_eq!(saved["saved"], true);
        s.run("view.arrangeAll", &json!({})).unwrap();
        assert!(s.view.side_by_side && s.view.synchronous_scrolling && s.view.arrange_all, "Arrange All asks for both");
        let r = s.run("view.arrangeAll", &json!({})).unwrap();
        assert_eq!(r["arranged"], true);
        assert_eq!(r["arrangedWindows"], 1);
        assert_eq!(r["windows"][0]["path"].as_str(), Some(path.to_string_lossy().as_ref()));
        assert!(s.view.arrange_all && s.view.side_by_side && s.view.synchronous_scrolling, "{r}");
        // A pressed switch turns off when asked, like the ribbon's toggle, and Arrange All is
        // repeatable: it puts both back on.
        s.run("view.sideBySide", &json!({"value": false})).unwrap();
        s.run("view.syncScroll", &json!({"value": false})).unwrap();
        assert!(!s.view.side_by_side && !s.view.synchronous_scrolling);
        s.run("view.arrangeAll", &json!({})).unwrap();
        assert!(s.view.arrange_all && s.view.side_by_side && s.view.synchronous_scrolling);
        s.run("view.sideBySide", &json!({"value": false})).unwrap();
        s.run("view.syncScroll", &json!({"value": false})).unwrap();
        assert!(!s.view.side_by_side && !s.view.synchronous_scrolling && s.view.arrange_all);
        s.run("view.switchWindows", &json!({})).unwrap();
        let windows = s.ui_requests.last().unwrap()["windows"].as_array().unwrap();
        assert_eq!(windows.len(), 1, "{windows:?}");
    }

    /// A Switch Windows request carries every open window (index, path, current), so the app
    /// can list them. One window per session for now, and the current one is marked.
    #[test]
    fn switch_windows_lists_the_open_windows() {
        let mut s = Session::new(Document::new());
        // Before any document is open the list is empty: the app says there is nothing to pick.
        s.run("view.switchWindows", &json!({})).unwrap();
        let req = s.ui_requests.last().unwrap();
        assert_eq!(req["open"], "switchWindows");
        assert!(req["windows"].as_array().unwrap().is_empty(), "{req:?}");
        let dir = scratch("switchWindows");
        let path = dir.path().join("one.docx");
        let _ = std::fs::create_dir_all(dir.path());
        s.run("file.saveAs", &json!({"path": path.to_string_lossy()})).unwrap();
        s.run("view.switchWindows", &json!({})).unwrap();
        let windows = s.ui_requests.last().unwrap()["windows"].as_array().unwrap();
        assert_eq!(windows.len(), 1, "{windows:?}");
        assert_eq!(windows[0]["index"].as_u64(), Some(0));
        assert_eq!(windows[0]["path"].as_str(), Some(path.to_string_lossy().as_ref()));
        assert_eq!(windows[0]["current"], true, "the one open window is the current one");
    }

    /// The two switches stay on in the state the ribbon reads, and Arrange All turns both on.
    #[test]
    fn side_by_side_and_sync_scroll_keep_their_state() {
        let mut s = Session::new(Document::new());
        let _dir = scratch("flags");
        s.run("view.sideBySide", &json!({"value": true})).unwrap();
        assert!(s.view.side_by_side);
        s.run("view.syncScroll", &json!({"value": true})).unwrap();
        assert!(s.view.synchronous_scrolling);
        // A switch that is passed a string or a number is refused, and keeps the old value.
        assert!(s.run("view.sideBySide", &json!({"value": "yes"})).is_err());
        assert!(s.run("view.syncScroll", &json!({"value": 1})).is_err());
        assert!(s.view.side_by_side);
        assert!(s.view.synchronous_scrolling);
        // Arrange All asks for both, and both show pressed in the ribbon.
        let dir = scratch("arrangeFlags");
        let path = dir.path().join("f.docx");
        s.run("file.saveAs", &json!({"path": path.to_string_lossy()})).unwrap();
        s.run("view.arrangeAll", &json!({})).unwrap();
        assert!(s.view.side_by_side && s.view.synchronous_scrolling && s.view.arrange_all);
        s.run("view.sideBySide", &json!({"value": false})).unwrap();
        s.run("view.syncScroll", &json!({"value": false})).unwrap();
        assert!(!s.view.side_by_side && !s.view.synchronous_scrolling);
        // Arrange All stays arranged: turning one switch off by hand does not undo the layout.
        assert!(s.view.arrange_all);
        s.run("view.arrangeAll", &json!({})).unwrap();
        assert!(s.view.side_by_side && s.view.synchronous_scrolling);
    }

    #[test]
    fn missing_window_count_defaults_to_one() {
        let mut value = serde_json::to_value(crate::ViewState::default()).unwrap();
        value.as_object_mut().unwrap().remove("windowCount");
        let restored: crate::ViewState = serde_json::from_value(value).unwrap();
        assert_eq!(restored.window_count, 1);
    }

    /// A scratch folder for a test, removed when the test ends (the tests clean up after
    /// themselves). The guard is held for the whole test, so the folder stays open.
    fn scratch(name: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("wordcraft-view-t133-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }

    struct Scratch(std::path::PathBuf);

    impl Scratch {
        fn path(&self) -> &std::path::Path {
            &self.0
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}
