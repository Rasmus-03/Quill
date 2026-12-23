use std::sync::Arc;

use wordcraft_doc::props::CharProps;
use wordcraft_doc::sync::{ConflictKind, merge};
use wordcraft_doc::{Block, Comment, Document, InlineObject, Paragraph, PartKind, Revision, RevisionKind};

fn para_block(p: Paragraph) -> Arc<Block> {
    Arc::new(Block::Para(p))
}

fn plain(text: &str, id: &str) -> Paragraph {
    let mut p = Paragraph::with_text(text, CharProps::default());
    p.sync_id = Some(id.to_string());
    p
}

fn doc_of(paras: Vec<Paragraph>) -> Document {
    let mut d = Document::new();
    d.body = paras.into_iter().map(para_block).collect();
    d
}

fn replace_with_plain(doc: &mut Document, index: usize, text: &str) {
    let old = doc.body[index].as_para().expect("paragraph").clone();
    let mut p = Paragraph::with_text(text, old.mark.clone());
    p.props = old.props.clone();
    p.sync_id = old.sync_id.clone();
    *Arc::make_mut(&mut doc.body[index]) = Block::Para(p);
}

fn equation_para(id: &str, linear: &str) -> Paragraph {
    let mut p = Paragraph::with_text("Formula: ", CharProps::default());
    p.sync_id = Some(id.to_string());
    let eq = InlineObject::Equation { linear: linear.into(), display: false, math: Default::default() };
    let end = p.len();
    p.insert_object(end, eq, &CharProps::default()).expect("insert equation");
    p
}

fn add_comment_at(doc: &mut Document, comment_id: u32, part_id: u32, text: &str) {
    let tmp = doc.add_part(PartKind::Comment, vec![para_block(Paragraph::with_text(text, CharProps::default()))]);
    let part = doc.parts.remove(&tmp).expect("temporary comment part");
    doc.parts.insert(part_id, part);
    doc.comments.insert(
        comment_id,
        Comment { author: "Tester".into(), initials: "T".into(), date: "2026-12-23T10:00:00Z".into(), parent: None, resolved: false, part: part_id },
    );
}

#[test]
fn merges_edits_to_different_paragraphs() {
    let base = doc_of(vec![plain("One", "10000001"), plain("Two", "10000002"), plain("Three", "10000003")]);
    let mut local = base.clone();
    replace_with_plain(&mut local, 0, "One local");
    let mut remote = base.clone();
    replace_with_plain(&mut remote, 2, "Three remote");

    let out = merge(&base, &local, &remote);
    assert!(out.conflicts.is_empty(), "{:?}", out.conflicts);
    let merged = out.merged.expect("merged");
    let texts: Vec<&str> = merged.body.iter().map(|b| b.as_para().expect("para").text.as_str()).collect();
    assert_eq!(texts, ["One local", "Two", "Three remote"]);
    let ids: Vec<&str> = merged.body.iter().map(|b| b.as_para().expect("para").sync_id.as_deref().unwrap_or("")).collect();
    assert_eq!(ids, ["10000001", "10000002", "10000003"]);
}

#[test]
fn merges_non_overlapping_text_edits_in_same_paragraph() {
    let base = doc_of(vec![plain("The quick brown fox", "10000001")]);
    let mut local = base.clone();
    replace_with_plain(&mut local, 0, "The quick red fox");
    let mut remote = base.clone();
    replace_with_plain(&mut remote, 0, "The quick brown cat");

    let out = merge(&base, &local, &remote);
    assert!(out.conflicts.is_empty(), "{:?}", out.conflicts);
    let merged = out.merged.expect("merged");
    assert_eq!(merged.body[0].as_para().expect("para").text, "The quick red cat");
}

#[test]
fn overlapping_same_paragraph_edits_become_a_conflict() {
    let base = doc_of(vec![plain("hello world", "10000001")]);
    let mut local = base.clone();
    replace_with_plain(&mut local, 0, "hello brave world");
    let mut remote = base.clone();
    replace_with_plain(&mut remote, 0, "hello bold world");

    let out = merge(&base, &local, &remote);
    assert!(out.merged.is_none());
    assert!(out.conflicts.iter().any(|c| c.kind == ConflictKind::Paragraph && c.key == "P:10000001"), "{:?}", out.conflicts);
}

#[test]
fn keeps_omml_comments_and_tracked_changes_when_other_paragraphs_are_edited() {
    let mut eq = equation_para("10000002", "x^2+1");
    eq.objects.push(InlineObject::Equation { linear: "unused".into(), display: false, math: Default::default() });
    eq.objects.pop();
    let mut reviewed = Paragraph::with_text("Reviewed", CharProps::default());
    reviewed.sync_id = Some("10000003".into());
    reviewed.insert_object(0, InlineObject::CommentStart { id: 7 }, &CharProps::default()).expect("comment start");
    let end = reviewed.len();
    reviewed.insert_object(end, InlineObject::CommentEnd { id: 7 }, &CharProps::default()).expect("comment end");
    let mut tracked = Paragraph::with_text("Tracked insertion", CharProps::default());
    tracked.sync_id = Some("10000004".into());
    tracked.mark.ins = Some(0);
    if let Some(run) = tracked.runs.first_mut() {
        run.props.ins = Some(0);
    }

    let mut base = doc_of(vec![plain("Overview", "10000001"), eq, reviewed, tracked, plain("End", "10000005")]);
    add_comment_at(&mut base, 7, 1, "Please check this OMML formula.");
    base.revisions.push(Revision::new(RevisionKind::Insert, "Word", "2026-12-23T10:00:00Z"));

    let mut local = base.clone();
    replace_with_plain(&mut local, 0, "Overview local");
    let mut remote = base.clone();
    replace_with_plain(&mut remote, 4, "End remote");

    let out = merge(&base, &local, &remote);
    assert!(out.conflicts.is_empty(), "{:?}", out.conflicts);
    let merged = out.merged.expect("merged");
    assert_eq!(merged.body.len(), 5);
    assert_eq!(merged.body[0].as_para().expect("para").text, "Overview local");
    assert_eq!(merged.body[4].as_para().expect("para").text, "End remote");

    let eq_para = merged.body[1].as_para().expect("equation para");
    assert_eq!(eq_para.objects.len(), 1);
    match &eq_para.objects[0] {
        InlineObject::Equation { linear, .. } => assert_eq!(linear, "x^2+1"),
        other => panic!("expected equation, got {other:?}"),
    }
    let reviewed_para = merged.body[2].as_para().expect("comment para");
    assert!(reviewed_para.objects.contains(&InlineObject::CommentStart { id: 7 }));
    assert!(reviewed_para.objects.contains(&InlineObject::CommentEnd { id: 7 }));
    let comment = merged.comments.get(&7).expect("comment metadata");
    assert_eq!(comment.part, 1);
    let comment_part = merged.parts.get(&1).expect("comment part");
    assert_eq!(comment_part.blocks[0].as_para().expect("para").text, "Please check this OMML formula.");
    assert_eq!(merged.revisions.len(), 1);
    assert_eq!(merged.revisions[0].author, "Word");
    let tracked_para = merged.body[3].as_para().expect("tracked para");
    assert_eq!(tracked_para.mark.ins, Some(0));
    assert_eq!(tracked_para.runs[0].props.ins, Some(0));
}

#[test]
fn one_sided_equation_edit_is_preserved_when_the_other_side_edits_elsewhere() {
    let base = doc_of(vec![equation_para("10000001", "x^2"), plain("Note", "10000002")]);
    let mut local = base.clone();
    *Arc::make_mut(&mut local.body[0]) = Block::Para(equation_para("10000001", "y^2+1"));
    let mut remote = base.clone();
    replace_with_plain(&mut remote, 1, "Note from Word");

    let out = merge(&base, &local, &remote);
    assert!(out.conflicts.is_empty(), "{:?}", out.conflicts);
    let merged = out.merged.expect("merged");
    let eq = merged.body[0].as_para().expect("equation para");
    match &eq.objects[0] {
        InlineObject::Equation { linear, .. } => assert_eq!(linear, "y^2+1"),
        other => panic!("expected equation, got {other:?}"),
    }
    assert_eq!(merged.body[1].as_para().expect("para").text, "Note from Word");
}

#[test]
fn concurrent_equation_paragraph_edits_conflict_instead_of_guessing() {
    let base = doc_of(vec![equation_para("10000001", "x^2"), plain("Note", "10000002")]);
    let mut local = base.clone();
    let mut lp = equation_para("10000001", "x^2");
    lp.insert_text(0, "L ", &CharProps::default()).expect("insert prefix");
    *Arc::make_mut(&mut local.body[0]) = Block::Para(lp);
    let mut remote = base.clone();
    let mut rp = equation_para("10000001", "x^2");
    rp.insert_text(0, "R ", &CharProps::default()).expect("insert prefix");
    *Arc::make_mut(&mut remote.body[0]) = Block::Para(rp);

    let out = merge(&base, &local, &remote);
    assert!(out.merged.is_none());
    assert!(out.conflicts.iter().any(|c| c.kind == ConflictKind::Paragraph && c.key == "P:10000001"), "{:?}", out.conflicts);
}

#[test]
fn both_sides_can_add_distinct_comments_and_preserve_existing_ones() {
    let mut base = doc_of(vec![plain("One", "10000001"), plain("Two", "10000002")]);
    add_comment_at(&mut base, 1, 1, "Base comment");
    let mut local = base.clone();
    add_comment_at(&mut local, 10, 10, "Local comment");
    replace_with_plain(&mut local, 0, "One local");
    let mut remote = base.clone();
    add_comment_at(&mut remote, 20, 20, "Remote comment");
    replace_with_plain(&mut remote, 1, "Two remote");

    let out = merge(&base, &local, &remote);
    assert!(out.conflicts.is_empty(), "{:?}", out.conflicts);
    let merged = out.merged.expect("merged");
    assert_eq!(merged.comments.keys().copied().collect::<Vec<_>>(), vec![1, 10, 20]);
    assert_eq!(merged.parts.len(), 3);
    assert_eq!(merged.body[0].as_para().expect("para").text, "One local");
    assert_eq!(merged.body[1].as_para().expect("para").text, "Two remote");
}

#[test]
fn works_on_files_without_paragraph_ids() {
    let base = doc_of(vec![Paragraph::with_text("Alpha", CharProps::default()), Paragraph::with_text("Beta", CharProps::default())]);
    assert!(base.body.iter().all(|b| b.as_para().expect("para").sync_id.is_none()));
    let mut local = base.clone();
    replace_with_plain(&mut local, 0, "Alpha local");
    let mut remote = base.clone();
    replace_with_plain(&mut remote, 1, "Beta remote");

    let out = merge(&base, &local, &remote);
    assert!(out.conflicts.is_empty(), "{:?}", out.conflicts);
    let merged = out.merged.expect("merged");
    assert_eq!(merged.body[0].as_para().expect("para").text, "Alpha local");
    assert_eq!(merged.body[1].as_para().expect("para").text, "Beta remote");
}

#[test]
fn tracks_insertions_in_order_between_existing_paragraphs() {
    let base = doc_of(vec![plain("A", "10000001"), plain("C", "10000003")]);
    let mut local = base.clone();
    local.body.insert(1, para_block(plain("B", "10000002")));
    let mut remote = base.clone();
    replace_with_plain(&mut remote, 1, "C remote");

    let out = merge(&base, &local, &remote);
    assert!(out.conflicts.is_empty(), "{:?}", out.conflicts);
    let merged = out.merged.expect("merged");
    let texts: Vec<&str> = merged.body.iter().map(|b| b.as_para().expect("para").text.as_str()).collect();
    assert_eq!(texts, ["A", "B", "C remote"]);
}

#[test]
fn incompatible_revision_tables_conflict() {
    let base = doc_of(vec![plain("A", "10000001")]);
    let mut local = base.clone();
    replace_with_plain(&mut local, 0, "A local");
    local.revisions.push(Revision::new(RevisionKind::Insert, "Local", "2026-12-23"));
    let mut remote = base.clone();
    replace_with_plain(&mut remote, 0, "A remote");
    remote.revisions.push(Revision::new(RevisionKind::Delete, "Word", "2026-12-23"));

    let out = merge(&base, &local, &remote);
    assert!(out.merged.is_none());
    assert!(out.conflicts.iter().any(|c| c.kind == ConflictKind::Revisions), "{:?}", out.conflicts);
}

#[test]
fn divergent_regenerated_paragraph_ids_do_not_duplicate_or_false_conflict() {
    let base = doc_of(vec![plain("One", "10000001"), plain("Two", "10000002")]);
    let mut local = base.clone();
    let mut one = Paragraph::with_text("One local", CharProps::default());
    one.sync_id = Some("AAAA0001".into());
    *Arc::make_mut(&mut local.body[0]) = Block::Para(one);
    let mut two = Paragraph::with_text("Two", CharProps::default());
    two.sync_id = Some("BBBB0002".into());
    *Arc::make_mut(&mut local.body[1]) = Block::Para(two);
    let mut remote = base.clone();
    replace_with_plain(&mut remote, 1, "Two remote");

    let out = merge(&base, &local, &remote);
    assert!(out.conflicts.is_empty(), "{:?}", out.conflicts);
    let merged = out.merged.expect("merged");
    let texts: Vec<&str> = merged.body.iter().map(|b| b.as_para().expect("para").text.as_str()).collect();
    assert_eq!(texts, ["One local", "Two remote"]);
    assert_eq!(merged.body.len(), 2);
}

#[test]
fn volatile_core_timestamps_do_not_conflict_on_disjoint_body_edits() {
    let mut base = doc_of(vec![plain("One", "10000001"), plain("Two", "10000002")]);
    base.core.modified = "2026-12-23T10:00:00Z".into();
    base.core.revision = 1;
    let mut local = base.clone();
    replace_with_plain(&mut local, 0, "One local");
    local.core.modified = "2026-12-23T11:00:00Z".into();
    local.core.last_modified_by = "Quill".into();
    local.core.revision = 2;
    let mut remote = base.clone();
    replace_with_plain(&mut remote, 1, "Two remote");
    remote.core.modified = "2026-12-23T12:00:00Z".into();
    remote.core.last_modified_by = "Word".into();
    remote.core.revision = 2;

    let out = merge(&base, &local, &remote);
    assert!(out.conflicts.is_empty(), "{:?}", out.conflicts);
    let merged = out.merged.expect("merged");
    assert_eq!(merged.body[0].as_para().expect("para").text, "One local");
    assert_eq!(merged.body[1].as_para().expect("para").text, "Two remote");
    assert_eq!(merged.core.modified, "2026-12-23T12:00:00Z");
    assert_eq!(merged.core.revision, 2);

    // Meaningful metadata edited differently on both sides still conflicts.
    let mut local_title = local.clone();
    local_title.core.title = "Local title".into();
    let mut remote_title = remote.clone();
    remote_title.core.title = "Word title".into();
    let out = merge(&base, &local_title, &remote_title);
    assert!(out.merged.is_none());
    assert!(out.conflicts.iter().any(|c| c.key == "core.title"), "{:?}", out.conflicts);
}
