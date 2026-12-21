# .doc writing support

**Gap #14**: `.doc` could not be written; Word 6/95 files are refused.

Landed here (t081): a minimal Word 97-2003 writer in `crates/docbin/src/write.rs`.

- Writes a valid OLE2 compound file with a `WordDocument` stream (FIB + UTF-16
  text) and a `0Table` stream (a one-piece `Clx`).
- Saves the body's text and paragraph breaks; table rows are flattened to
  tab-separated paragraphs. `.dot` sets the FIB's template flag.
- `io_ext::save` sends `.doc`/`.dot` saves to it, and the reader opens the
  result, so text and paragraph structure survive save → reopen.
- Tests: `write::tests` round-trip text, Unicode, empty documents and the
  template flag; `doc_save_writes_a_file_the_reader_opens` covers the engine's
  save/open path.

Still open: direct character and paragraph formatting, styles, tables,
pictures, headers/footers/notes and the other stories are not written yet.
Word 6/95 files remain refused.

Related: file-format-parity.md
