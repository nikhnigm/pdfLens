//! `defined_words`, `defined_word_add` and `defined_word_remove`: underlines tagged in the PDF.

use pdfcraft_automation::{Automation, Content, ToolError};
use serde_json::{Value, json};

/// A PDF whose page `i` shows the lines `pages[i]`, 12 pt Helvetica, 20 pt apart.
fn text_pdf(pages: &[&[&str]]) -> Vec<u8> {
    let n = pages.len();
    let mut objs: Vec<Vec<u8>> = vec![b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()];
    let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", 4 + 2 * i)).collect();
    objs.push(format!("<< /Type /Pages /Kids [{}] /Count {n} /MediaBox [0 0 300 300] >>", kids.join(" ")).into_bytes());
    objs.push(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec());
    for (i, lines) in pages.iter().enumerate() {
        objs.push(format!("<< /Type /Page /Parent 2 0 R /Contents {} 0 R /Resources << /Font << /F1 3 0 R >> >> >>", 5 + 2 * i).into_bytes());
        let mut body = String::from("BT /F1 12 Tf 20 260 Td");
        for (j, line) in lines.iter().enumerate() {
            if j > 0 {
                body.push_str(" 0 -20 Td");
            }
            body.push_str(&format!(" ({line}) Tj"));
        }
        body.push_str(" ET");
        objs.push(format!("<< /Length {} >>\nstream\n{body}\nendstream", body.len()).into_bytes());
    }
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend_from_slice(o);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for o in offsets {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1).as_bytes());
    out
}

/// "Foucault" three times on two pages, "ephemeral" once.
fn book() -> Vec<u8> {
    text_pdf(&[&["Few thinkers matched Foucault.", "Critics read Foucault as a pessimist."], &["The ephemeral lectures of Foucault."]])
}

fn ok(a: &mut Automation, tool: &str, args: Value) -> Value {
    match a.call(tool, &args) {
        Ok(mut c) => match c.remove(0) {
            Content::Json(v) => v,
            other => panic!("{tool}: expected JSON, got {other:?}"),
        },
        Err(e) => panic!("{tool} {args}: {e}"),
    }
}

fn open(bytes: Vec<u8>) -> (tempfile::TempDir, Automation, u64) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("book.pdf"), bytes).unwrap();
    let mut a = Automation::new().with_root(dir.path()).unwrap();
    let doc = ok(&mut a, "doc_open", json!({"path": "book.pdf"}))["doc"].as_u64().unwrap();
    (dir, a, doc)
}

/// The type of each comment in the document.
fn kinds(a: &mut Automation, doc: u64) -> Vec<String> {
    let list = ok(a, "comment_list", json!({"doc": doc}));
    list["comments"].as_array().unwrap().iter().map(|c| c["type"].as_str().unwrap_or("").to_owned()).collect()
}

#[test]
fn defined_words_survive_save_and_reopen() {
    let (_dir, mut a, doc) = open(book());
    let added = ok(&mut a, "defined_word_add", json!({"doc": doc, "text": "Foucault", "meaning": "A French philosopher."}));
    assert_eq!((added["occurrences"].as_u64(), added["pages"].as_u64()), (Some(3), Some(2)));
    ok(&mut a, "doc_save", json!({"doc": doc}));
    ok(&mut a, "doc_close", json!({"doc": doc}));
    let again = ok(&mut a, "doc_open", json!({"path": "book.pdf"}))["doc"].as_u64().unwrap();
    let words = ok(&mut a, "defined_words", json!({"doc": again}));
    assert_eq!(words["words"], json!([{"text": "foucault", "occurrences": 3, "pages": 2, "meaning": "A French philosopher."}]));
    assert_eq!(words["capped"], json!(false));
}

#[test]
fn removing_a_word_removes_every_underline() {
    let (_dir, mut a, doc) = open(book());
    ok(&mut a, "defined_word_add", json!({"doc": doc, "text": "Foucault", "meaning": "A French philosopher."}));
    ok(&mut a, "defined_word_add", json!({"doc": doc, "text": "ephemeral", "meaning": "Lasting a short time."}));
    ok(&mut a, "defined_word_remove", json!({"doc": doc, "text": "foucault"}));
    let words = ok(&mut a, "defined_words", json!({"doc": doc}));
    assert_eq!(words["words"].as_array().unwrap().len(), 1);
    assert_eq!(words["words"][0]["text"], "ephemeral");
    ok(&mut a, "defined_word_remove", json!({"doc": doc, "all": true}));
    assert!(kinds(&mut a, doc).is_empty());
}

#[test]
fn wavy_is_saved_as_squiggly() {
    let (_dir, mut a, doc) = open(book());
    ok(&mut a, "defined_word_add", json!({"doc": doc, "text": "Foucault", "style": "wavy"}));
    assert_eq!(kinds(&mut a, doc), ["Squiggly", "Squiggly"], "one per page");
    assert_eq!(ok(&mut a, "defined_words", json!({"doc": doc}))["words"][0]["text"], "foucault");
}

#[test]
fn not_saving_leaves_the_document_alone() {
    let (_dir, mut a, doc) = open(book());
    let added = ok(&mut a, "defined_word_add", json!({"doc": doc, "text": "Foucault", "save": false}));
    assert_eq!(added["occurrences"].as_u64(), Some(3));
    assert!(kinds(&mut a, doc).is_empty());
}

#[test]
fn a_word_not_in_the_document_is_refused() {
    let (_dir, mut a, doc) = open(book());
    let e = a.call("defined_word_add", &json!({"doc": doc, "text": "Derrida"})).unwrap_err();
    assert!(matches!(&e, ToolError::InvalidArgs(m) if m.contains("does not appear")), "{e}");
    let e = a.call("defined_word_add", &json!({"doc": doc, "text": "one two three four"})).unwrap_err();
    assert!(matches!(&e, ToolError::InvalidArgs(m) if m.contains("one to three words")), "{e}");
    let e = a.call("defined_word_remove", &json!({"doc": doc, "text": "Derrida"})).unwrap_err();
    assert!(matches!(&e, ToolError::InvalidArgs(m) if m.contains("is not a defined word")), "{e}");
}

#[test]
fn a_page_without_text_defines_nothing() {
    let (_dir, mut a, doc) = open(text_pdf(&[&[]]));
    let e = a.call("defined_word_add", &json!({"doc": doc, "text": "Foucault"})).unwrap_err();
    assert!(matches!(&e, ToolError::InvalidArgs(m) if m.contains("does not appear")), "{e}");
    assert_eq!(ok(&mut a, "defined_words", json!({"doc": doc}))["words"], json!([]));
}

#[test]
fn a_word_already_defined_is_not_underlined_twice() {
    let (_dir, mut a, doc) = open(book());
    ok(&mut a, "defined_word_add", json!({"doc": doc, "text": "Foucault"}));
    let e = a.call("defined_word_add", &json!({"doc": doc, "text": "foucault"})).unwrap_err();
    assert!(matches!(&e, ToolError::InvalidArgs(m) if m.contains("already a defined word")), "{e}");
    assert_eq!(kinds(&mut a, doc).len(), 2, "one underline per page, as before");
}
