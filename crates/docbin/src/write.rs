//! A minimal writer for the Word 97-2003 binary format ([MS-DOC]).
//!
//! It writes the document's text and paragraph/page breaks as a valid Word 97 `.doc`: a compound
//! file with a `WordDocument` stream (FIB + UTF-16 text) and a `0Table` stream (a one-piece
//! `Clx`). Direct character and paragraph formatting, styles, tables, pictures and the other
//! stories are not represented yet; they fall back to Normal when the file is opened again.
//! The reader ([`crate::read`]) accepts what the writer produces, so saving and reopening keeps
//! the text and its paragraph structure.

use std::io::Write;

use wordcraft_doc::{Block, Document};

use crate::DocbinError;

/// Offset in the `WordDocument` stream where the text piece starts (past the FIB).
const TEXT_FC: u32 = 0x600;
/// Offset in the `0Table` stream where the `Clx` is placed.
const CLX_AT: u32 = 0x40;
/// `cbRgFcLcb` for `nFib` 0x00C1 (Word 97).
const CB_RG_FCLCB: u16 = 0x005D;
/// The `Clx`/piece-table pair index inside `FibRgFcLcb97`.
const CLX_PAIR: usize = 33;

/// Write a document as a Word 97-2003 binary file (`.doc`).
pub fn write(doc: &Document) -> Result<Vec<u8>, DocbinError> {
    write_as(doc, false)
}

/// [`write`] for a template (`.dot`), which sets the FIB's `fDot` flag.
pub fn write_as(doc: &Document, template: bool) -> Result<Vec<u8>, DocbinError> {
    let text = body_text(doc);
    let ccp_text = text.encode_utf16().count() as u32;

    // The text lives in the WordDocument stream as one uncompressed UTF-16 piece.
    let mut word = vec![0u8; TEXT_FC as usize];
    for unit in text.encode_utf16() {
        word.extend_from_slice(&unit.to_le_bytes());
    }

    let plc = plcpcd(ccp_text, TEXT_FC);
    let mut clx = Vec::with_capacity(5 + plc.len());
    clx.push(0x02); // Pcdt
    clx.extend_from_slice(&(plc.len() as u32).to_le_bytes());
    clx.extend_from_slice(&plc);

    let mut table = vec![0u8; CLX_AT as usize];
    table.extend_from_slice(&clx);

    let fib = fib_bytes(ccp_text, word.len() as u32, clx.len() as u32, template);
    if word.len() < fib.len() {
        return Err(DocbinError::Malformed("the text starts inside the FIB".into()));
    }
    word[..fib.len()].copy_from_slice(&fib);

    compound(&[("WordDocument", &word), ("0Table", &table)])
}

/// The body as Word text: each paragraph's text followed by a paragraph mark (`\r`), with
/// table rows flattened to tab-separated lines. Inline objects contribute their plain text.
fn body_text(doc: &Document) -> String {
    let mut out = String::new();
    for block in &doc.body {
        match &**block {
            Block::Para(p) => {
                out.push_str(&p.plain_text());
                out.push('\r');
            }
            Block::Table(t) => {
                for row in &t.rows {
                    let mut first = true;
                    for cell in &row.cells {
                        if !first {
                            out.push('\t');
                        }
                        first = false;
                        let mut s = String::new();
                        text_of(&cell.blocks, &mut s);
                        out.push_str(s.trim_end_matches('\r').replace('\r', " ").as_str());
                    }
                    out.push('\r');
                }
            }
        }
    }
    // Word ends the last paragraph with a mark; an empty document still has one.
    if out.is_empty() {
        out.push('\r');
    }
    out
}

/// Flatten nested blocks (a table cell may hold tables) to text separated by paragraph marks.
fn text_of(blocks: &[std::sync::Arc<Block>], out: &mut String) {
    for block in blocks {
        match &**block {
            Block::Para(p) => {
                out.push_str(&p.plain_text());
                out.push('\r');
            }
            Block::Table(t) => {
                for row in &t.rows {
                    let mut first = true;
                    for cell in &row.cells {
                        if !first {
                            out.push('\t');
                        }
                        first = false;
                        text_of(&cell.blocks, out);
                    }
                    out.push('\r');
                }
            }
        }
    }
}

/// A one-piece `PlcPcd`: `aCp[2]` (0 and `ccp`) then one `Pcd` at `text_fc`, uncompressed.
fn plcpcd(ccp: u32, text_fc: u32) -> Vec<u8> {
    let mut v = Vec::with_capacity(4 + 4 + 8);
    v.extend_from_slice(&0u32.to_le_bytes());
    v.extend_from_slice(&ccp.to_le_bytes());
    v.extend_from_slice(&[0, 0]); // Pcd flags
    v.extend_from_slice(&text_fc.to_le_bytes()); // fc, no fCompressed bit
    v.extend_from_slice(&0u16.to_le_bytes()); // prm
    v
}

/// A minimal Word 97 FIB: `FibBase` + `csw`/`rgw` + `cslw`/`rglw` + `cbRgFcLcb` pairs + `cswNew`.
fn fib_bytes(ccp_text: u32, word_len: u32, clx_len: u32, template: bool) -> Vec<u8> {
    let mut v = vec![0u8; 0x9A + CB_RG_FCLCB as usize * 8 + 2];
    let put16 = |v: &mut Vec<u8>, at: usize, x: u16| v[at..at + 2].copy_from_slice(&x.to_le_bytes());
    let put32 = |v: &mut Vec<u8>, at: usize, x: u32| v[at..at + 4].copy_from_slice(&x.to_le_bytes());
    put16(&mut v, 0x00, 0xA5EC); // wIdent
    put16(&mut v, 0x02, 0x00C1); // nFib: Word 97
    // fExtChar, plus fDot for a template.
    put16(&mut v, 0x0A, 0x1000 | u16::from(template));
    put16(&mut v, 0x0C, 0x00BF); // nFibBack
    put16(&mut v, 0x20, 0x000E); // csw
    put16(&mut v, 0x3E, 0x0016); // cslw
    put32(&mut v, 0x40, word_len); // rglw[0] = cbMac
    put32(&mut v, 0x4C, ccp_text); // rglw[3] = ccpText
    put16(&mut v, 0x98, CB_RG_FCLCB);
    put32(&mut v, 0x9A + CLX_PAIR * 8, CLX_AT);
    put32(&mut v, 0x9A + CLX_PAIR * 8 + 4, clx_len);
    v
}

/// Build an in-memory compound file holding the given root streams.
fn compound(streams: &[(&str, &[u8])]) -> Result<Vec<u8>, DocbinError> {
    let mut comp = cfb::CompoundFile::create(std::io::Cursor::new(Vec::new())).map_err(|e| DocbinError::Malformed(format!("compound file: {e}")))?;
    for (name, data) in streams {
        let mut s = comp.create_stream(format!("/{name}")).map_err(|e| DocbinError::Malformed(format!("stream {name}: {e}")))?;
        s.write_all(data).map_err(|e| DocbinError::Malformed(format!("stream {name}: {e}")))?;
    }
    Ok(comp.into_inner().into_inner())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use wordcraft_doc::para::{InlineObject, OBJ};
    use wordcraft_doc::props::CharProps;
    use wordcraft_doc::{Block, Document, Paragraph, StoryRef};

    use super::{write, write_as};

    fn para(text: &str) -> Arc<Block> {
        Arc::new(Block::Para(Paragraph::with_text(text, CharProps::default())))
    }

    fn doc(paragraphs: &[&str]) -> Document {
        let mut d = Document::new();
        d.body = paragraphs.iter().map(|t| para(t)).collect();
        d
    }

    #[test]
    fn text_and_paragraphs_round_trip() {
        let d = doc(&["Hello", "Wörld — 日本語", ""]);
        let bytes = write(&d).unwrap();
        assert!(bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]), "an OLE2 compound file");
        let back = crate::read(&bytes).unwrap();
        assert_eq!(back.plain_text(StoryRef::Body), d.plain_text(StoryRef::Body));
        let texts: Vec<String> = back.body.iter().filter_map(|b| b.as_para().map(|p| p.text.clone())).collect();
        assert_eq!(texts, ["Hello", "Wörld — 日本語", ""]);
    }

    #[test]
    fn empty_document_writes_one_empty_paragraph() {
        let d = Document::new();
        let bytes = write(&d).unwrap();
        let back = crate::read(&bytes).unwrap();
        assert_eq!(back.plain_text(StoryRef::Body), "");
    }

    #[test]
    fn template_flag_does_not_change_the_text() {
        let d = doc(&["Template"]);
        let back = crate::read(&write_as(&d, true).unwrap()).unwrap();
        assert_eq!(back.plain_text(StoryRef::Body), "Template");
    }

    #[test]
    fn page_and_column_breaks_round_trip() {
        let mut d = Document::new();
        let mut p = Paragraph::with_text("Before", CharProps::default());
        p.text.push('\u{000C}');
        p.text.push_str("After");
        p.text.push('\u{000E}');
        p.text.push_str("End");
        d.body = vec![Arc::new(Block::Para(p))];
        let back = crate::read(&write(&d).unwrap()).unwrap();
        assert_eq!(back.plain_text(StoryRef::Body), "Before\u{000C}After\u{000E}End");
    }

    #[test]
    fn inline_field_text_round_trips_as_plain_text() {
        let mut p = Paragraph::with_text("Page ", CharProps::default());
        p.text.push(OBJ);
        p.objects.push(InlineObject::Field { instr: "PAGE".into(), result: "7".into(), locked: false, code: false });
        let mut d = Document::new();
        d.body = vec![Arc::new(Block::Para(p))];
        let back = crate::read(&write(&d).unwrap()).unwrap();
        assert_eq!(back.plain_text(StoryRef::Body), "Page 7");
    }
}
