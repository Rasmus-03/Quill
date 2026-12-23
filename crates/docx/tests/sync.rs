use std::sync::Arc;

use wordcraft_doc::props::CharProps;
use wordcraft_doc::{Block, Comment, Document, InlineObject, Paragraph, PartKind, Revision, RevisionKind};
use wordcraft_docx::sync::{SnapshotStore, VersionComparison, compare_versions, merge_docx, sha256_hex};

fn block(p: Paragraph) -> Arc<Block> {
    Arc::new(Block::Para(p))
}

fn plain(text: &str, id: &str) -> Paragraph {
    let mut p = Paragraph::with_text(text, CharProps::default());
    p.sync_id = Some(id.to_string());
    p
}

fn equation_para(id: &str, linear: &str) -> Paragraph {
    let mut p = Paragraph::with_text("Formula: ", CharProps::default());
    p.sync_id = Some(id.to_string());
    p.insert_object(
        p.len(),
        InlineObject::Equation { linear: linear.into(), display: false, math: Default::default() },
        &CharProps::default(),
    )
    .expect("insert equation");
    p
}

fn base_document() -> Document {
    let mut d = Document::new();
    let mut reviewed = Paragraph::with_text("Reviewed", CharProps::default());
    reviewed.sync_id = Some("10000003".into());
    reviewed.insert_object(0, InlineObject::CommentStart { id: 1 }, &CharProps::default()).expect("comment start");
    let end = reviewed.len();
    reviewed.insert_object(end, InlineObject::CommentEnd { id: 1 }, &CharProps::default()).expect("comment end");

    let mut tracked = Paragraph::with_text("Tracked insertion", CharProps::default());
    tracked.sync_id = Some("10000004".into());
    tracked.mark.ins = Some(0);
    if let Some(run) = tracked.runs.first_mut() {
        run.props.ins = Some(0);
    }

    let part = d.add_part(PartKind::Comment, vec![block(Paragraph::with_text("Check the OMML formula.", CharProps::default()))]);
    d.comments.insert(
        1,
        Comment {
            author: "Word Reviewer".into(),
            initials: "WR".into(),
            date: "2026-12-23T10:00:00Z".into(),
            parent: None,
            resolved: false,
            part,
        },
    );
    d.revisions.push(Revision::new(RevisionKind::Insert, "Word", "2026-12-23T10:00:00Z"));
    d.body = vec![
        block(plain("Overview", "10000001")),
        block(equation_para("10000002", "x^2+1")),
        block(reviewed),
        block(tracked),
        block(plain("End", "10000005")),
    ];
    d
}

fn replace_para(mut d: Document, index: usize, text: &str) -> Document {
    let old = d.body[index].as_para().expect("paragraph").clone();
    let mut p = Paragraph::with_text(text, old.mark.clone());
    p.props = old.props.clone();
    p.sync_id = old.sync_id.clone();
    *Arc::make_mut(&mut d.body[index]) = Block::Para(p);
    d
}

#[test]
fn compare_versions_reports_the_four_relations() {
    assert_eq!(compare_versions(b"base", b"base", b"base"), VersionComparison::Equal);
    assert_eq!(compare_versions(b"base", b"changed", b"changed"), VersionComparison::Equal);
    assert_eq!(compare_versions(b"base", b"changed", b"base"), VersionComparison::LocalAhead);
    assert_eq!(compare_versions(b"base", b"base", b"changed"), VersionComparison::RemoteAhead);
    assert_eq!(compare_versions(b"base", b"local", b"remote"), VersionComparison::Diverged);
}

#[test]
fn unchanged_local_returns_remote_bytes_exactly() {
    let base = base_document();
    let base_bytes = wordcraft_docx::write(&base).expect("write base");
    let remote_doc = replace_para(base.clone(), 4, "End from Word");
    let remote_bytes = wordcraft_docx::write(&remote_doc).expect("write remote");

    let out = merge_docx(&base_bytes, &base_bytes, &remote_bytes).expect("merge");
    assert_eq!(out.comparison, VersionComparison::RemoteAhead);
    assert!(out.is_merged());
    assert_eq!(out.merged_bytes.as_deref(), Some(remote_bytes.as_slice()));
    assert_eq!(out.merged_id.as_deref(), Some(sha256_hex(&remote_bytes).as_str()));
    assert_eq!(out.merged.expect("doc").body[4].as_para().expect("para").text, "End from Word");
}

#[test]
fn merge_docx_preserves_omml_comments_and_tracked_changes() {
    let base = base_document();
    let base_bytes = wordcraft_docx::write(&base).expect("write base");
    let local_bytes = wordcraft_docx::write(&replace_para(base.clone(), 0, "Overview from Quill")).expect("write local");
    let remote_bytes = wordcraft_docx::write(&replace_para(base.clone(), 4, "End from Word")).expect("write remote");

    let out = merge_docx(&base_bytes, &local_bytes, &remote_bytes).expect("merge");
    assert_eq!(out.comparison, VersionComparison::Diverged);
    assert!(out.is_merged(), "{:?}", out.conflicts);
    let merged_bytes = out.merged_bytes.clone().expect("merged bytes");
    let merged = wordcraft_docx::read(&merged_bytes).expect("read merged");
    assert_eq!(merged.body[0].as_para().expect("para").text, "Overview from Quill");
    assert_eq!(merged.body[4].as_para().expect("para").text, "End from Word");

    let eq = merged.body[1].as_para().expect("equation paragraph");
    assert_eq!(eq.objects.len(), 1);
    match &eq.objects[0] {
        InlineObject::Equation { linear, math, .. } => {
            assert_eq!(linear, "x^2+1");
            assert_eq!(math.nodes, wordcraft_doc::math::parse_linear("x^2+1"));
        }
        other => panic!("expected OMML equation, got {other:?}"),
    }

    let reviewed = merged.body[2].as_para().expect("comment anchor paragraph");
    assert!(reviewed.objects.contains(&InlineObject::CommentStart { id: 1 }));
    assert!(reviewed.objects.contains(&InlineObject::CommentEnd { id: 1 }));
    let comment = merged.comments.get(&1).expect("comment metadata");
    assert_eq!(comment.author, "Word Reviewer");
    let comment_part = merged.parts.get(&comment.part).expect("comment part");
    assert_eq!(comment_part.blocks[0].as_para().expect("para").text, "Check the OMML formula.");

    assert_eq!(merged.revisions.len(), 1);
    assert_eq!(merged.revisions[0].author, "Word");
    let tracked = merged.body[3].as_para().expect("tracked paragraph");
    assert_eq!(tracked.mark.ins, Some(0));
    assert_eq!(tracked.runs[0].props.ins, Some(0));
    assert_eq!(tracked.text, "Tracked insertion");
}

#[test]
fn conflicting_omml_edits_return_a_conflict_without_merged_bytes() {
    let base = base_document();
    let base_bytes = wordcraft_docx::write(&base).expect("write base");
    let mut local = base.clone();
    *Arc::make_mut(&mut local.body[1]) = Block::Para(equation_para("10000002", "y^2"));
    let mut remote = base.clone();
    *Arc::make_mut(&mut remote.body[1]) = Block::Para(equation_para("10000002", "z^2"));
    let local_bytes = wordcraft_docx::write(&local).expect("write local");
    let remote_bytes = wordcraft_docx::write(&remote).expect("write remote");

    let out = merge_docx(&base_bytes, &local_bytes, &remote_bytes).expect("merge");
    assert_eq!(out.comparison, VersionComparison::Diverged);
    assert!(out.is_conflict());
    assert!(out.merged.is_none());
    assert!(out.merged_bytes.is_none());
    assert!(out.conflicts.iter().any(|c| c.key == "P:10000002"), "{:?}", out.conflicts);
}

#[test]
fn snapshots_are_bounded_deduplicated_and_keep_metadata() {
    let mut store = SnapshotStore::new(2);
    let a = store.push(vec![1, 2, 3], Some("etag-a".into()), Some("1".into()), "base");
    assert_eq!(a.id, sha256_hex(&[1, 2, 3]));
    let b = store.push(vec![4, 5], Some("etag-b".into()), Some("2".into()), "remote");
    assert_eq!(store.len(), 2);
    // Pushing identical bytes moves the snapshot to newest instead of duplicating it.
    let a2 = store.push(vec![1, 2, 3], Some("etag-a2".into()), Some("3".into()), "merged");
    assert_eq!(a2.id, a.id);
    assert_eq!(store.len(), 2);
    assert_eq!(store.latest().expect("latest").id, a.id);
    assert_eq!(store.get(&a.id).expect("a").etag.as_deref(), Some("etag-a2"));
    let c = store.push(vec![6], None, None, "local");
    assert_eq!(store.len(), 2);
    assert!(store.get(&b.id).is_none(), "oldest snapshot is evicted");
    assert!(store.get(&a.id).is_some());
    assert_eq!(store.latest().expect("latest").id, c.id);
    assert_eq!(store.get(&c.id).expect("c").label, "local");
}

#[test]
fn paragraph_ids_survive_docx_round_trip() {
    let d = base_document();
    let bytes = wordcraft_docx::write(&d).expect("write");
    let r = wordcraft_docx::read(&bytes).expect("read");
    let ids: Vec<String> = r
        .body
        .iter()
        .filter_map(|b| b.as_para().and_then(|p| p.sync_id.clone()))
        .collect();
    assert_eq!(ids, ["10000001", "10000002", "10000003", "10000004", "10000005"]);
}
