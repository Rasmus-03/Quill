//! Conflict-safe three-way merge for the document model.
//!
//! The merge is deliberately conservative: it combines edits to different paragraphs, tables,
//! comments, parts and metadata, and merges non-overlapping plain-text edits inside one
//! paragraph. Everything else (overlapping text edits, formatting conflicts, a paragraph with
//! inline objects such as OMML equations edited on both sides, a table edited on both sides,
//! incompatible tracked-change tables) becomes a registered conflict instead of a guess.
//! That keeps OMML, comments and tracked changes intact and never silently drops a side.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Debug;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::para::Run;
use crate::props::CharProps;
use crate::{Block, Blocks, Document, Paragraph};

/// What kind of change could not be merged automatically.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ConflictKind {
    Paragraph,
    Table,
    Block,
    Order,
    Part,
    Comment,
    Revisions,
    Metadata,
    Media,
    Passthrough,
    Id,
}

/// One registered merge conflict. A merge with any conflicts produces no merged document.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeConflict {
    pub kind: ConflictKind,
    /// Stable identity of the thing that conflicted (paragraph/table key, part id, field name).
    pub key: String,
    /// Human-readable reason. UI text can map this, but the detail is useful in sync history.
    pub detail: String,
}

/// Result of a three-way merge. Exactly one of `merged` and `conflicts` is meaningful:
/// `conflicts` is empty iff `merged` is `Some`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeOutcome {
    pub merged: Option<Document>,
    pub conflicts: Vec<MergeConflict>,
}

impl MergeOutcome {
    pub fn is_conflict(&self) -> bool {
        !self.conflicts.is_empty()
    }
}

/// Ensure every paragraph in the body has a valid, unique `w14:paraId`-style id.
/// Existing ids are kept (upper-cased); missing conflicts get fresh ids.
pub fn ensure_sync_ids(doc: &mut Document) {
    let mut all = BTreeSet::new();
    collect_doc_ids(doc, &mut all);
    let mut id_gen = IdGen::new(all);
    let mut seen = BTreeSet::new();
    ensure_base_ids(&mut doc.body, &mut id_gen, &mut seen);
}

fn valid_sync_id(id: &str) -> Option<String> {
    let id = id.trim();
    (id.len() == 8 && id.bytes().all(|b| b.is_ascii_hexdigit()) && id.bytes().any(|b| b != b'0')).then(|| id.to_ascii_uppercase())
}

fn collect_block_ids(blocks: &Blocks, out: &mut BTreeSet<String>) {
    for b in blocks {
        match &**b {
            Block::Para(p) => {
                if let Some(id) = p.sync_id.as_deref().and_then(valid_sync_id) {
                    out.insert(id);
                }
            }
            Block::Table(t) => {
                for row in &t.rows {
                    for cell in &row.cells {
                        collect_block_ids(&cell.blocks, out);
                    }
                }
            }
        }
    }
}

fn collect_doc_ids(doc: &Document, out: &mut BTreeSet<String>) {
    collect_block_ids(&doc.body, out);
    for part in doc.parts.values() {
        collect_block_ids(&part.blocks, out);
    }
}

struct IdGen {
    used: BTreeSet<String>,
    next: u32,
}

impl IdGen {
    fn new(used: BTreeSet<String>) -> Self {
        let max = used.iter().filter_map(|id| u32::from_str_radix(id, 16).ok()).max();
        let start = match max {
            Some(m) if m < 0xF000_0000 => m.saturating_add(1),
            _ => 0x2000_0000,
        };
        IdGen { used, next: start.max(0x1000_0000) }
    }

    fn fresh(&mut self) -> String {
        loop {
            let value = self.next;
            self.next = self.next.wrapping_add(1);
            if self.next < 0x1000_0000 {
                self.next = 0x1000_0000;
            }
            let id = format!("{value:08X}");
            if value != 0 && self.used.insert(id.clone()) {
                return id;
            }
        }
    }
}

fn ensure_base_ids(blocks: &mut Blocks, id_gen: &mut IdGen, seen: &mut BTreeSet<String>) {
    for b in blocks.iter_mut() {
        match Arc::make_mut(b) {
            Block::Para(p) => {
                let kept = p.sync_id.as_deref().and_then(valid_sync_id).filter(|id| seen.insert(id.clone()));
                let id = kept.unwrap_or_else(|| id_gen.fresh());
                seen.insert(id.clone());
                p.sync_id = Some(id);
            }
            Block::Table(t) => {
                for row in &mut t.rows {
                    for cell in &mut row.cells {
                        ensure_base_ids(&mut cell.blocks, id_gen, seen);
                    }
                }
            }
        }
    }
}

fn sanitize_side_ids(blocks: &mut Blocks, ids: &mut BTreeSet<String>) {
    for b in blocks.iter_mut() {
        match Arc::make_mut(b) {
            Block::Para(p) => {
                let id = p.sync_id.as_deref().and_then(valid_sync_id).filter(|id| ids.insert(id.clone()));
                p.sync_id = id;
            }
            Block::Table(t) => {
                for row in &mut t.rows {
                    for cell in &mut row.cells {
                        sanitize_side_ids(&mut cell.blocks, ids);
                    }
                }
            }
        }
    }
}

fn fresh_for_para(p: &mut Paragraph, id_gen: &mut IdGen, ids: &mut BTreeSet<String>) {
    if p.sync_id.is_none() {
        let id = id_gen.fresh();
        ids.insert(id.clone());
        p.sync_id = Some(id);
    }
}

fn fresh_missing(blocks: &mut Blocks, id_gen: &mut IdGen, ids: &mut BTreeSet<String>) {
    for b in blocks.iter_mut() {
        match Arc::make_mut(b) {
            Block::Para(p) => fresh_for_para(p, id_gen, ids),
            Block::Table(t) => {
                for row in &mut t.rows {
                    for cell in &mut row.cells {
                        fresh_missing(&mut cell.blocks, id_gen, ids);
                    }
                }
            }
        }
    }
}

fn adopt_para(
    base: &Paragraph,
    side: &mut Paragraph,
    id_gen: &mut IdGen,
    ids: &mut BTreeSet<String>,
    base_ids: &BTreeSet<String>,
) {
    let Some(base_id) = base.sync_id.clone() else {
        fresh_for_para(side, id_gen, ids);
        return;
    };
    match side.sync_id.clone() {
        Some(side_id) if side_id == base_id => {}
        Some(side_id) => {
            // A matched/pair block with an id that never existed in the baseline is the same
            // paragraph with a regenerated id (e.g. a producer that rewrote w14:paraId). Reconcile
            // it to the baseline id so it cannot become a duplicate "new" paragraph. A side id
            // that exists in the baseline is a real identity (possibly moved) and is kept.
            if !base_ids.contains(&side_id) && !ids.contains(&base_id) {
                ids.remove(&side_id);
                ids.insert(base_id.clone());
                side.sync_id = Some(base_id);
            }
        }
        None => {
            if ids.insert(base_id.clone()) {
                side.sync_id = Some(base_id);
            } else {
                fresh_for_para(side, id_gen, ids);
            }
        }
    }
}

fn align_pair(
    base: &Block,
    side: &mut Block,
    id_gen: &mut IdGen,
    ids: &mut BTreeSet<String>,
    base_ids: &BTreeSet<String>,
) {
    match (base, side) {
        (Block::Para(bp), Block::Para(sp)) => adopt_para(bp, sp, id_gen, ids, base_ids),
        (Block::Table(bt), Block::Table(st)) => {
            let same_shape = bt.rows.len() == st.rows.len()
                && bt.rows.iter().zip(&st.rows).all(|(br, sr)| br.cells.len() == sr.cells.len());
            if same_shape {
                for (br, sr) in bt.rows.iter().zip(st.rows.iter_mut()) {
                    for (bc, sc) in br.cells.iter().zip(sr.cells.iter_mut()) {
                        align_side_blocks(&bc.blocks, &mut sc.blocks, id_gen, ids, base_ids);
                    }
                }
            } else {
                for row in &mut st.rows {
                    for cell in &mut row.cells {
                        fresh_missing(&mut cell.blocks, id_gen, ids);
                    }
                }
            }
        }
        (_, side) => fresh_missing_block(side, id_gen, ids),
    }
}

fn fresh_missing_block(block: &mut Block, id_gen: &mut IdGen, ids: &mut BTreeSet<String>) {
    match block {
        Block::Para(p) => {
            if p.sync_id.is_none() {
                let id = id_gen.fresh();
                ids.insert(id.clone());
                p.sync_id = Some(id);
            }
        }
        Block::Table(t) => {
            for row in &mut t.rows {
                for cell in &mut row.cells {
                    fresh_missing(&mut cell.blocks, id_gen, ids);
                }
            }
        }
    }
}

fn lcs_pairs(base: &Blocks, side: &Blocks) -> Vec<(usize, usize)> {
    let n = base.len();
    let m = side.len();
    if n == 0 || m == 0 || n.saturating_mul(m) > 4_000_000 {
        return Vec::new();
    }
    let mut dp = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i][j] = if base[i] == side[j] {
                dp[i + 1][j + 1].saturating_add(1)
            } else {
                dp[i + 1][j].max(dp[i][j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut pairs = Vec::new();
    while i < n && j < m {
        if base[i] == side[j] {
            pairs.push((i, j));
            i += 1;
            j += 1;
        } else if dp[i + 1][j] >= dp[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    pairs
}

fn align_gap(
    base: &Blocks,
    b0: usize,
    b1: usize,
    side: &mut Blocks,
    s0: usize,
    s1: usize,
    id_gen: &mut IdGen,
    ids: &mut BTreeSet<String>,
    base_ids: &BTreeSet<String>,
) {
    if b1.saturating_sub(b0) == s1.saturating_sub(s0) && b1 > b0 {
        // Same number of unmatched blocks in the gap: treat them as edits of the base blocks.
        // This is what aligns modified paragraphs in files that have no w14:paraId at all.
        for offset in 0..(b1 - b0) {
            align_pair(&base[b0 + offset], Arc::make_mut(&mut side[s0 + offset]), id_gen, ids, base_ids);
        }
    } else {
        for block in &mut side[s0..s1] {
            fresh_missing_block(Arc::make_mut(block), id_gen, ids);
        }
    }
}

fn align_side_blocks(
    base: &Blocks,
    side: &mut Blocks,
    id_gen: &mut IdGen,
    ids: &mut BTreeSet<String>,
    base_ids: &BTreeSet<String>,
) {
    let pairs = lcs_pairs(base, side);
    let mut bcur = 0;
    let mut scur = 0;
    for (bi, sj) in pairs {
        if bi < bcur || sj < scur {
            continue;
        }
        align_gap(base, bcur, bi, side, scur, sj, id_gen, ids, base_ids);
        align_pair(&base[bi], Arc::make_mut(&mut side[sj]), id_gen, ids, base_ids);
        bcur = bi + 1;
        scur = sj + 1;
    }
    align_gap(base, bcur, base.len(), side, scur, side.len(), id_gen, ids, base_ids);
}

fn first_para_id(blocks: &Blocks) -> Option<String> {
    for b in blocks {
        match &**b {
            Block::Para(p) => {
                if let Some(id) = p.sync_id.clone() {
                    return Some(id);
                }
            }
            Block::Table(t) => {
                for row in &t.rows {
                    for cell in &row.cells {
                        if let Some(id) = first_para_id(&cell.blocks) {
                            return Some(id);
                        }
                    }
                }
            }
        }
    }
    None
}

fn table_hash(t: &crate::Table) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for byte in format!("{t:?}").bytes() {
        h ^= u64::from(byte);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

fn first_para_in_table(t: &crate::Table) -> Option<String> {
    for row in &t.rows {
        for cell in &row.cells {
            if let Some(id) = first_para_id(&cell.blocks) {
                return Some(id);
            }
        }
    }
    None
}

fn block_key(block: &Block) -> String {
    match block {
        Block::Para(p) => format!("P:{}", p.sync_id.as_deref().unwrap_or("MISSING")),
        Block::Table(t) => match first_para_in_table(t) {
            Some(id) => format!("T:{id}"),
            None => format!("T:HASH{:016X}", table_hash(t)),
        },
    }
}

fn index_blocks(blocks: &Blocks) -> Result<(Vec<String>, BTreeMap<String, Block>), MergeConflict> {
    let mut keys = Vec::with_capacity(blocks.len());
    let mut map = BTreeMap::new();
    for block in blocks {
        let key = block_key(block);
        if map.contains_key(&key) {
            return Err(MergeConflict {
                kind: ConflictKind::Id,
                key,
                detail: "duplicate stable paragraph id in document".into(),
            });
        }
        keys.push(key.clone());
        map.insert(key, (**block).clone());
    }
    Ok((keys, map))
}

fn conflict_kind_for(block: &Block) -> ConflictKind {
    match block {
        Block::Para(_) => ConflictKind::Paragraph,
        Block::Table(_) => ConflictKind::Table,
    }
}

fn add_order_edges(
    keys: &[String],
    surviving: &BTreeSet<String>,
    edges: &mut BTreeMap<String, BTreeSet<String>>,
    indeg: &mut BTreeMap<String, usize>,
) {
    let mut iter = keys.iter().filter(|key| surviving.contains(*key));
    let Some(mut prev) = iter.next() else { return };
    for key in iter {
        if prev != key && edges.entry(prev.clone()).or_default().insert(key.clone()) {
            *indeg.entry(key.clone()).or_insert(0) += 1;
        }
        prev = key;
    }
}

#[allow(clippy::too_many_lines)]
fn merge_blocks(
    base: &Blocks,
    local: &Blocks,
    remote: &Blocks,
    conflicts: &mut Vec<MergeConflict>,
) -> Blocks {
    let (base_keys, base_map) = match index_blocks(base) {
        Ok(v) => v,
        Err(c) => {
            conflicts.push(c);
            return base.clone();
        }
    };
    let (local_keys, local_map) = match index_blocks(local) {
        Ok(v) => v,
        Err(c) => {
            conflicts.push(c);
            return base.clone();
        }
    };
    let (remote_keys, remote_map) = match index_blocks(remote) {
        Ok(v) => v,
        Err(c) => {
            conflicts.push(c);
            return base.clone();
        }
    };

    let mut all_keys = BTreeSet::new();
    all_keys.extend(base_keys.iter().cloned());
    all_keys.extend(local_keys.iter().cloned());
    all_keys.extend(remote_keys.iter().cloned());

    let mut resolved: BTreeMap<String, Block> = BTreeMap::new();
    for key in all_keys {
        let b = base_map.get(&key);
        let l = local_map.get(&key);
        let r = remote_map.get(&key);
        match (b, l, r) {
            (Some(b), Some(l), Some(r)) => {
                if l == r {
                    resolved.insert(key, l.clone());
                } else if l == b {
                    resolved.insert(key, r.clone());
                } else if r == b {
                    resolved.insert(key, l.clone());
                } else {
                    match (b, l, r) {
                        (Block::Para(bp), Block::Para(lp), Block::Para(rp)) => match merge_paragraph(bp, lp, rp) {
                            Ok(p) => {
                                resolved.insert(key, Block::Para(p));
                            }
                            Err(detail) => {
                                conflicts.push(MergeConflict { kind: ConflictKind::Paragraph, key: key.clone(), detail });
                                resolved.insert(key, b.clone());
                            }
                        },
                        (Block::Table(_), Block::Table(_), Block::Table(_)) => {
                            conflicts.push(MergeConflict {
                                kind: ConflictKind::Table,
                                key: key.clone(),
                                detail: "table was changed on both sides; keep as a conflict so no cell, OMML equation or tracked change is lost".into(),
                            });
                            resolved.insert(key, b.clone());
                        }
                        _ => {
                            conflicts.push(MergeConflict {
                                kind: ConflictKind::Block,
                                key: key.clone(),
                                detail: "block type changed on both sides".into(),
                            });
                            resolved.insert(key, b.clone());
                        }
                    }
                }
            }
            (Some(b), None, Some(r)) => {
                if r != b {
                    conflicts.push(MergeConflict {
                        kind: conflict_kind_for(b),
                        key: key.clone(),
                        detail: "deleted in Quill/local but changed in the other version".into(),
                    });
                }
                // Deleted (unchanged on the other side) or conflicted: the merge has no result.
                if r != b {
                    resolved.insert(key, b.clone());
                }
            }
            (Some(b), Some(l), None) => {
                if l != b {
                    conflicts.push(MergeConflict {
                        kind: conflict_kind_for(b),
                        key: key.clone(),
                        detail: "deleted in the other version but changed in Quill/local".into(),
                    });
                }
                if l != b {
                    resolved.insert(key, b.clone());
                }
            }
            (Some(_), None, None) => {}
            (None, Some(l), None) => {
                resolved.insert(key, l.clone());
            }
            (None, None, Some(r)) => {
                resolved.insert(key, r.clone());
            }
            (None, Some(l), Some(r)) => {
                if l == r {
                    resolved.insert(key, l.clone());
                } else {
                    conflicts.push(MergeConflict {
                        kind: conflict_kind_for(l),
                        key: key.clone(),
                        detail: "the same new paragraph id was inserted differently on both sides".into(),
                    });
                    resolved.insert(key, l.clone());
                }
            }
            (None, None, None) => {}
        }
    }

    let surviving: BTreeSet<String> = resolved.keys().cloned().collect();
    let mut edges: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut indeg: BTreeMap<String, usize> = surviving.iter().map(|key| (key.clone(), 0)).collect();
    add_order_edges(&local_keys, &surviving, &mut edges, &mut indeg);
    add_order_edges(&remote_keys, &surviving, &mut edges, &mut indeg);

    let mut rank: BTreeMap<String, usize> = BTreeMap::new();
    for (i, key) in local_keys.iter().enumerate() {
        rank.insert(key.clone(), i);
    }
    for (i, key) in remote_keys.iter().enumerate() {
        rank.entry(key.clone()).or_insert(1_000_000 + i);
    }

    let mut ready: BTreeSet<(usize, String)> = BTreeSet::new();
    for key in &surviving {
        if indeg.get(key).copied().unwrap_or(0) == 0 {
            ready.insert((rank.get(key).copied().unwrap_or(usize::MAX), key.clone()));
        }
    }
    let mut order = Vec::with_capacity(surviving.len());
    while let Some((r, key)) = ready.iter().next().cloned() {
        ready.remove(&(r, key.clone()));
        order.push(key.clone());
        if let Some(nexts) = edges.get(&key) {
            for next in nexts {
                if let Some(d) = indeg.get_mut(next) {
                    *d = d.saturating_sub(1);
                    if *d == 0 {
                        ready.insert((rank.get(next).copied().unwrap_or(usize::MAX), next.clone()));
                    }
                }
            }
        }
    }
    if order.len() != surviving.len() {
        conflicts.push(MergeConflict {
            kind: ConflictKind::Order,
            key: "body".into(),
            detail: "paragraph or table order was changed in incompatible ways".into(),
        });
        return base.clone();
    }

    let mut out = Vec::with_capacity(order.len());
    for key in order {
        if let Some(block) = resolved.remove(&key) {
            out.push(Arc::new(block));
        }
    }
    out
}

fn text_edit(base: &str, side: &str) -> Option<TextEdit> {
    if base == side {
        return None;
    }
    let bc: Vec<(usize, char)> = base.char_indices().collect();
    let sc: Vec<(usize, char)> = side.char_indices().collect();
    let mut pre = 0;
    while pre < bc.len() && pre < sc.len() && bc[pre].1 == sc[pre].1 {
        pre += 1;
    }
    let mut suf = 0;
    while suf < bc.len() - pre && suf < sc.len() - pre && bc[bc.len() - 1 - suf].1 == sc[sc.len() - 1 - suf].1 {
        suf += 1;
    }
    let start = if pre < bc.len() { bc[pre].0 } else { base.len() };
    let end = if suf > 0 { bc[bc.len() - suf].0 } else { base.len() };
    let sstart = if pre < sc.len() { sc[pre].0 } else { side.len() };
    let send = if suf > 0 { sc[sc.len() - suf].0 } else { side.len() };
    Some(TextEdit { start, end, replacement: side[sstart..send].to_string() })
}

#[derive(Clone, Debug)]
struct TextEdit {
    start: usize,
    end: usize,
    replacement: String,
}

fn apply_text_edits(base: &str, mut edits: Vec<TextEdit>) -> Result<String, String> {
    edits.sort_by(|a, b| {
        a.start
            .cmp(&b.start)
            .then_with(|| (a.end != a.start).cmp(&(b.end != b.start)))
            .then_with(|| a.end.cmp(&b.end))
    });
    let mut out = String::with_capacity(base.len());
    let mut pos = 0usize;
    for (i, edit) in edits.iter().enumerate() {
        if let Some(prev) = i.checked_sub(1).and_then(|p| edits.get(p)) {
            if prev.start == edit.start && prev.end == edit.end && prev.replacement == edit.replacement {
                continue;
            }
            if prev.start == prev.end && edit.start == edit.end && prev.start == edit.start {
                return Err("both sides inserted different text at the same position".into());
            }
        }
        if edit.start < pos || edit.end < edit.start || edit.end > base.len() {
            return Err("overlapping text edits in the same paragraph".into());
        }
        out.push_str(&base[pos..edit.start]);
        out.push_str(&edit.replacement);
        pos = edit.end;
    }
    out.push_str(&base[pos..]);
    Ok(out)
}

fn uniform_char_props(p: &Paragraph) -> Option<CharProps> {
    if p.text.is_empty() {
        return p.runs.is_empty().then(|| p.mark.clone());
    }
    let first = p.runs.first()?.props.clone();
    if p.runs.iter().all(|r| r.props == first) && p.runs.iter().map(|r| r.len).sum::<usize>() == p.text.len() {
        Some(first)
    } else {
        None
    }
}

fn merge_paragraph(base: &Paragraph, local: &Paragraph, remote: &Paragraph) -> Result<Paragraph, String> {
    if base.props != local.props
        || base.props != remote.props
        || base.mark != local.mark
        || base.mark != remote.mark
        || base.objects != local.objects
        || base.objects != remote.objects
        || base.section != local.section
        || base.section != remote.section
    {
        return Err("paragraph properties, section or inline objects changed on both sides".into());
    }
    if !base.objects.is_empty() || !local.objects.is_empty() || !remote.objects.is_empty() {
        return Err("paragraph contains inline objects (for example an OMML equation); concurrent edits need manual review".into());
    }
    let bprops = uniform_char_props(base).ok_or_else(|| "paragraph has mixed character formatting".to_string())?;
    let lprops = uniform_char_props(local).ok_or_else(|| "paragraph has mixed character formatting".to_string())?;
    let rprops = uniform_char_props(remote).ok_or_else(|| "paragraph has mixed character formatting".to_string())?;
    if bprops != lprops || bprops != rprops {
        return Err("character formatting changed on both sides or differs between versions".into());
    }
    let le = text_edit(&base.text, &local.text);
    let re = text_edit(&base.text, &remote.text);
    let text = match (le, re) {
        (None, None) => base.text.clone(),
        (None, Some(_)) => remote.text.clone(),
        (Some(_), None) => local.text.clone(),
        (Some(l), Some(r)) => apply_text_edits(&base.text, vec![l, r])?,
    };
    let mut out = base.clone();
    out.text = text;
    out.runs = if out.text.is_empty() {
        Vec::new()
    } else {
        vec![Run { len: out.text.len(), props: bprops }]
    };
    out.touch();
    Ok(out)
}

fn merge_atomic<T: Clone + PartialEq>(
    field: &str,
    base: &T,
    local: &T,
    remote: &T,
    out: &mut T,
    conflicts: &mut Vec<MergeConflict>,
) {
    if local == remote {
        *out = local.clone();
    } else if local == base {
        *out = remote.clone();
    } else if remote == base {
        *out = local.clone();
    } else {
        conflicts.push(MergeConflict {
            kind: ConflictKind::Metadata,
            key: field.into(),
            detail: format!("{field} changed differently on both sides"),
        });
        *out = base.clone();
    }
}

fn merge_map<K: Ord + Clone + Debug, V: Clone + PartialEq>(
    kind: ConflictKind,
    name: &str,
    base: &BTreeMap<K, V>,
    local: &BTreeMap<K, V>,
    remote: &BTreeMap<K, V>,
    out: &mut BTreeMap<K, V>,
    conflicts: &mut Vec<MergeConflict>,
) {
    let mut keys: BTreeSet<&K> = BTreeSet::new();
    keys.extend(base.keys());
    keys.extend(local.keys());
    keys.extend(remote.keys());
    for key in keys {
        let b = base.get(key);
        let l = local.get(key);
        let r = remote.get(key);
        if l == r {
            if let Some(v) = l {
                out.insert(key.clone(), v.clone());
            }
        } else if l == b {
            if let Some(v) = r {
                out.insert(key.clone(), v.clone());
            }
        } else if r == b {
            if let Some(v) = l {
                out.insert(key.clone(), v.clone());
            }
        } else {
            conflicts.push(MergeConflict {
                kind,
                key: format!("{name} {key:?}"),
                detail: format!("{name} entry changed differently on both sides"),
            });
            if let Some(v) = b {
                out.insert(key.clone(), v.clone());
            }
        }
    }
}

fn revisions_extend(revs: &[crate::Revision], base: &[crate::Revision]) -> bool {
    revs.len() >= base.len() && revs[..base.len()] == *base
}

fn merge_core(
    base: &crate::CoreProps,
    local: &crate::CoreProps,
    remote: &crate::CoreProps,
    out: &mut crate::CoreProps,
    conflicts: &mut Vec<MergeConflict>,
) {
    let mut merged = base.clone();
    merge_atomic("core.title", &base.title, &local.title, &remote.title, &mut merged.title, conflicts);
    merge_atomic("core.subject", &base.subject, &local.subject, &remote.subject, &mut merged.subject, conflicts);
    merge_atomic("core.creator", &base.creator, &local.creator, &remote.creator, &mut merged.creator, conflicts);
    merge_atomic("core.keywords", &base.keywords, &local.keywords, &remote.keywords, &mut merged.keywords, conflicts);
    merge_atomic("core.description", &base.description, &local.description, &remote.description, &mut merged.description, conflicts);
    merge_atomic("core.category", &base.category, &local.category, &remote.category, &mut merged.category, conflicts);
    // A normal save on both sides updates these volatile fields. They must not turn disjoint
    // paragraph edits into a metadata conflict.
    merged.last_modified_by = if local.last_modified_by == remote.last_modified_by {
        local.last_modified_by.clone()
    } else if local.last_modified_by == base.last_modified_by {
        remote.last_modified_by.clone()
    } else if remote.last_modified_by == base.last_modified_by {
        local.last_modified_by.clone()
    } else {
        local.last_modified_by.clone()
    };
    merged.created = if local.created == remote.created {
        local.created.clone()
    } else if local.created == base.created {
        remote.created.clone()
    } else if remote.created == base.created {
        local.created.clone()
    } else {
        local.created.clone()
    };
    merged.modified = if local.modified == remote.modified {
        local.modified.clone()
    } else if local.modified == base.modified {
        remote.modified.clone()
    } else if remote.modified == base.modified {
        local.modified.clone()
    } else {
        local.modified.clone().max(remote.modified.clone())
    };
    merged.revision = if local.revision == remote.revision {
        local.revision
    } else if local.revision == base.revision {
        remote.revision
    } else if remote.revision == base.revision {
        local.revision
    } else {
        local.revision.max(remote.revision)
    };
    *out = merged;
}

fn merge_revisions(
    base: &[crate::Revision],
    local: &[crate::Revision],
    remote: &[crate::Revision],
    out: &mut Vec<crate::Revision>,
    conflicts: &mut Vec<MergeConflict>,
) {
    if local == remote {
        *out = local.to_vec();
    } else if local == base && revisions_extend(remote, base) {
        *out = remote.to_vec();
    } else if remote == base && revisions_extend(local, base) {
        *out = local.to_vec();
    } else {
        conflicts.push(MergeConflict {
            kind: ConflictKind::Revisions,
            key: "revisions".into(),
            detail: "tracked changes were changed differently on both sides; keep as conflict so revision ids and change tracking stay intact".into(),
        });
        *out = base.to_vec();
    }
}

/// Three-way merge of `local` and `remote` against their common `base`.
///
/// If `local == base` or `remote == base`, the other document is returned unchanged. Otherwise
/// stable paragraph ids (`w14:paraId`, or deterministic ids assigned when a file has none) align
/// paragraphs and tables. A conflict is returned for every ambiguous change; in that case
/// `merged` is `None` and nothing should be uploaded.
pub fn merge(base: &Document, local: &Document, remote: &Document) -> MergeOutcome {
    if local == base {
        return MergeOutcome { merged: Some(remote.clone()), conflicts: Vec::new() };
    }
    if remote == base {
        return MergeOutcome { merged: Some(local.clone()), conflicts: Vec::new() };
    }
    if local == remote {
        return MergeOutcome { merged: Some(local.clone()), conflicts: Vec::new() };
    }

    let mut b = base.clone();
    let mut l = local.clone();
    let mut r = remote.clone();

    let mut all_ids = BTreeSet::new();
    collect_doc_ids(&b, &mut all_ids);
    collect_doc_ids(&l, &mut all_ids);
    collect_doc_ids(&r, &mut all_ids);
    let mut id_gen = IdGen::new(all_ids);
    let mut seen_base = BTreeSet::new();
    ensure_base_ids(&mut b.body, &mut id_gen, &mut seen_base);
    let mut base_ids = BTreeSet::new();
    collect_block_ids(&b.body, &mut base_ids);
    for side in [&mut l, &mut r] {
        let mut ids = BTreeSet::new();
        sanitize_side_ids(&mut side.body, &mut ids);
        align_side_blocks(&b.body, &mut side.body, &mut id_gen, &mut ids, &base_ids);
    }

    let mut conflicts = Vec::new();
    let body = merge_blocks(&b.body, &l.body, &r.body, &mut conflicts);
    let mut merged = base.clone();
    merged.body = body;

    let mut parts = BTreeMap::new();
    merge_map(ConflictKind::Part, "part", &b.parts, &l.parts, &r.parts, &mut parts, &mut conflicts);
    merged.parts = parts;

    let mut comments = BTreeMap::new();
    merge_map(ConflictKind::Comment, "comment", &b.comments, &l.comments, &r.comments, &mut comments, &mut conflicts);
    merged.comments = comments;

    let mut media = BTreeMap::new();
    merge_map(ConflictKind::Media, "media", &b.media, &l.media, &r.media, &mut media, &mut conflicts);
    merged.media = media;

    let mut passthrough = BTreeMap::new();
    merge_map(ConflictKind::Passthrough, "passthrough part", &b.passthrough, &l.passthrough, &r.passthrough, &mut passthrough, &mut conflicts);
    merged.passthrough = passthrough;

    let mut revisions = Vec::new();
    merge_revisions(&b.revisions, &l.revisions, &r.revisions, &mut revisions, &mut conflicts);
    merged.revisions = revisions;

    merge_atomic("lastSection", &b.last_section, &l.last_section, &r.last_section, &mut merged.last_section, &mut conflicts);
    merge_atomic("styles", &b.styles, &l.styles, &r.styles, &mut merged.styles, &mut conflicts);
    merge_atomic("numbering", &b.numbering, &l.numbering, &r.numbering, &mut merged.numbering, &mut conflicts);
    merge_atomic("settings", &b.settings, &l.settings, &r.settings, &mut merged.settings, &mut conflicts);
    merge_core(&b.core, &l.core, &r.core, &mut merged.core, &mut conflicts);
    merge_atomic("sources", &b.sources, &l.sources, &r.sources, &mut merged.sources, &mut conflicts);
    merge_atomic("customProps", &b.custom_props, &l.custom_props, &r.custom_props, &mut merged.custom_props, &mut conflicts);
    merge_atomic("footnoteSeparators", &b.footnote_separators, &l.footnote_separators, &r.footnote_separators, &mut merged.footnote_separators, &mut conflicts);
    merge_atomic("endnoteSeparators", &b.endnote_separators, &l.endnote_separators, &r.endnote_separators, &mut merged.endnote_separators, &mut conflicts);

    if conflicts.is_empty() {
        MergeOutcome { merged: Some(merged), conflicts }
    } else {
        MergeOutcome { merged: None, conflicts }
    }
}
