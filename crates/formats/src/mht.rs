use wordcraft_doc::Document;

const MAX_MHT_BYTES: usize = 64 * 1024 * 1024;

pub fn import(bytes: &[u8]) -> Result<Document, String> {
    if bytes.len() > MAX_MHT_BYTES {
        return Err("MHT file is too large".into());
    }
    let text = String::from_utf8_lossy(bytes);
    let html = text
        .split("\r\n\r\n")
        .chain(text.split("\n\n"))
        .find(|part| {
            let lower = part.to_ascii_lowercase();
            lower.contains("content-type: text/html") || lower.contains("<html")
        })
        .unwrap_or(text.as_ref());
    let body = html.find("\r\n\r\n").map(|i| &html[i + 4..]).or_else(|| html.find("\n\n").map(|i| &html[i + 2..])).unwrap_or(html);
    let body = body.trim_start_matches("--wordcraft-mht").trim();
    Ok(crate::html::import(body))
}

pub fn export(doc: &Document) -> Vec<u8> {
    let html = crate::html::export(doc);
    format!(
        "From: WordCraft\r\nMIME-Version: 1.0\r\nContent-Type: multipart/related; boundary=\"wordcraft-mht\"\r\n\r\n--wordcraft-mht\r\nContent-Type: text/html; charset=\"utf-8\"\r\nContent-Location: document.html\r\n\r\n{html}\r\n--wordcraft-mht--\r\n"
    )
    .into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use wordcraft_doc::StoryRef;

    #[test]
    fn mht_import_and_export_are_bounded() {
        let back = import(b"Content-Type: text/html\n\n<html><body><p>MHT text</p></body></html>").unwrap();
        assert!(back.plain_text(StoryRef::Body).contains("MHT text"));
        assert!(String::from_utf8(export(&Document::from_text("MHT text"))).unwrap().contains("multipart/related"));
    }

    #[test]
    fn oversized_mht_is_rejected() {
        assert!(import(&vec![b'x'; MAX_MHT_BYTES + 1]).is_err());
    }
}
