//! `ask`: a question about a whole document, answered by a stand-in provider that prints back
//! what it was sent.

use pdfcraft_automation::{Automation, Content, ToolError, tools};
use serde_json::{Value, json};

/// A PDF whose page `i` shows the text `pages[i]`.
fn text_pdf(pages: &[&str]) -> Vec<u8> {
    let n = pages.len();
    let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", 4 + 2 * i)).collect();
    let mut p = pdfcraft_testkit::Pdf::new()
        .obj("<< /Type /Catalog /Pages 2 0 R >>")
        .obj(format!("<< /Type /Pages /Kids [{}] /Count {n} /MediaBox [0 0 300 300] >>", kids.join(" ")))
        .obj("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>");
    for (i, t) in pages.iter().enumerate() {
        p = p.obj(format!("<< /Type /Page /Parent 2 0 R /Contents {} 0 R /Resources << /Font << /F1 3 0 R >> >> >>", 5 + 2 * i));
        p = p.stream("", format!("BT /F1 12 Tf 20 260 Td ({t}) Tj ET"));
    }
    p.build()
}

/// A command that prints its stdin.
fn echo() -> &'static str {
    if cfg!(windows) { "cmd /C more" } else { "cat" }
}

fn setup(pages: &[&str]) -> (Automation, u64, std::path::PathBuf) {
    setup_pdf(text_pdf(pages), pages.len())
}

/// A PDF of `n` pages whose page `i` shows `lines(i)`, one under another in small type.
fn lined_pdf(n: usize, lines: impl Fn(usize) -> Vec<String>) -> Vec<u8> {
    let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", 4 + 2 * i)).collect();
    let mut p = pdfcraft_testkit::Pdf::new()
        .obj("<< /Type /Catalog /Pages 2 0 R >>")
        .obj(format!("<< /Type /Pages /Kids [{}] /Count {n} /MediaBox [0 0 300 300] >>", kids.join(" ")))
        .obj("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>");
    for i in 0..n {
        let shown: Vec<String> = lines(i).iter().map(|l| format!("({l}) Tj T*")).collect();
        p = p.obj(format!("<< /Type /Page /Parent 2 0 R /Contents {} 0 R /Resources << /Font << /F1 3 0 R >> >> >>", 5 + 2 * i));
        p = p.stream("", format!("BT /F1 4 Tf 5 TL 5 295 Td {} ET", shown.join(" ")));
    }
    p.build()
}

fn setup_pdf(pdf: Vec<u8>, n: usize) -> (Automation, u64, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("pdfcraft-automation-ask-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("doc.pdf"), pdf).unwrap();
    let mut a = Automation::new().with_root(&dir).unwrap();
    let doc = call(&mut a, "doc_open", json!({"path": "doc.pdf"})).unwrap()["doc"].as_u64().unwrap();
    (a, doc, dir)
}

fn call(a: &mut Automation, tool: &str, args: Value) -> Result<Value, ToolError> {
    a.call(tool, &args).map(|mut c| match c.remove(0) {
        Content::Json(v) => v,
        other => panic!("{tool}: expected JSON, got {other:?}"),
    })
}

#[test]
fn ask_answers_from_document_with_custom_provider() {
    let (mut a, doc, _dir) = setup(&["Notice is sixty days", "Signed by Dana"]);
    let r = call(&mut a, "ask", json!({"doc": doc, "question": "What is the notice period?", "provider": "custom", "command": echo()})).unwrap();
    let answer = r["answer"].as_str().unwrap();
    assert!(answer.contains("<page n=\"1\">") && answer.contains("<page n=\"2\">"), "{answer}");
    assert!(answer.contains("sixty days") && answer.contains("What is the notice period?"), "{answer}");
    assert_eq!(r["pages_read"], json!([1, 2]));
    assert_eq!(r["partial"], false);
}

#[test]
fn ask_pages_limits_what_is_read() {
    let (mut a, doc, _dir) = setup(&["one", "two", "three"]);
    let r = call(&mut a, "ask", json!({"doc": doc, "question": "q", "pages": [2], "provider": "custom", "command": echo()})).unwrap();
    assert_eq!(r["pages_read"], json!([2]));
    assert!(!r["answer"].as_str().unwrap().contains("<page n=\"1\">"));
}

#[test]
fn ask_too_large_sends_pages_matching_the_question() {
    // 320 pages of about 2,000 characters: over the 150,000-token limit, so not every page goes.
    let pdf = lined_pdf(320, |i| {
        let mut lines = vec!["Words about the weather and the sea.".to_owned(); 54];
        if i == 319 {
            lines[0] = "Anil was her brother.".to_owned();
        }
        lines
    });
    let (mut a, doc, _dir) = setup_pdf(pdf, 320);
    let r = call(&mut a, "ask", json!({"doc": doc, "question": "Who is Anil?", "provider": "custom", "command": echo()})).unwrap();
    assert_eq!(r["partial"], true);
    let read: Vec<u64> = r["pages_read"].as_array().unwrap().iter().filter_map(Value::as_u64).collect();
    assert!(read.contains(&320), "the page naming Anil: {read:?}");
    assert!(read.contains(&1), "then the first pages: {read:?}");
}

#[test]
fn ask_rejects_bad_arguments() {
    let (mut a, doc, _dir) = setup(&["x", "y", "z", "w"]);
    let unknown = call(&mut a, "ask", json!({"doc": doc, "question": "q", "provider": "gemini"})).unwrap_err();
    assert!(unknown.to_string().contains("claude, codex, custom"), "{unknown}");
    let no_command = call(&mut a, "ask", json!({"doc": doc, "question": "q", "provider": "custom"})).unwrap_err();
    assert!(no_command.to_string().contains("needs command"), "{no_command}");
    let empty = call(&mut a, "ask", json!({"doc": doc, "question": "  ", "provider": "custom", "command": echo()})).unwrap_err();
    assert!(empty.to_string().contains("question"), "{empty}");
    let page = call(&mut a, "ask", json!({"doc": doc, "question": "q", "pages": [9], "provider": "custom", "command": echo()})).unwrap_err();
    assert!(page.to_string().contains("out of range"), "{page}");
}

#[test]
fn ask_is_advertised_as_running_outside_programs() {
    let def = tools().into_iter().find(|t| t.name == "ask").unwrap();
    assert!(!def.read_only);
}
