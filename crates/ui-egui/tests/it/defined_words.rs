//! Defined words: a defined word underlined wherever it appears, saved as annotations or on screen.

use egui::{Event, Modifiers, PointerButton};
use egui_kittest::Harness;
use pdfcraft_ai::{ProviderConfig, ProviderKind};
use pdfcraft_ui_egui::{DefineState, PdfCraftApp};

/// One 300×400 page: "ephemeral" on the first line and "Ephemeral" on the second.
fn fixture() -> Vec<u8> {
    let body = "BT /F1 14 Tf 40 350 Td (It was an ephemeral joy.) Tj 0 -30 Td (Ephemeral, then gone.) Tj ET";
    let objs = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 400] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_string(),
        format!("<< /Length {} >>\nstream\n{body}\nendstream", body.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
    ];
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for o in offsets {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1).as_bytes());
    out
}

/// A provider that answers "Brief." to anything.
fn echo() -> String {
    if cfg!(windows) { "cmd /C echo Brief.".into() } else { "sh -c \"echo Brief.\"".into() }
}

/// The app on the fixture, Define on, with `prefs` applied to the underline settings.
fn harness(prefs: impl FnOnce(&mut pdfcraft_ui_egui::AiPrefs) + 'static) -> Harness<'static, PdfCraftApp> {
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
        let mut app = PdfCraftApp::new();
        app.set_option("language", "en").unwrap();
        app.open_bytes("text.pdf", None, fixture()).expect("opens");
        app.ai.enabled = true;
        app.ai.provider = ProviderConfig { kind: ProviderKind::Custom, custom: echo(), ..ProviderConfig::default() };
        prefs(&mut app.ai);
        app
    });
    h.run_steps(4);
    crate::support::settle(&mut h);
    h
}

/// Defines "ephemeral" (glyphs 10 to 18 of the first line) and waits for the answer.
fn define(h: &mut Harness<'static, PdfCraftApp>) {
    h.state_mut().views[0].select_text(0, 10, 18);
    h.run_steps(3);
    assert!(h.state_mut().execute("ai.define"));
    crate::support::wait_until(h, "the answer", |app| state(app) == Some(DefineState::Answer("Brief.".into())));
}

fn state(app: &PdfCraftApp) -> Option<DefineState> {
    app.define_popup.as_ref().map(|p| p.state().clone())
}

/// The subjects of the document's annotations.
fn subjects(app: &PdfCraftApp) -> Vec<String> {
    let doc = app.session.get(app.views[0].id).expect("open");
    doc.info.annotations.iter().map(|a| a.subject.clone().unwrap_or_default()).collect()
}

fn dirty(app: &PdfCraftApp) -> bool {
    app.session.get(app.views[0].id).is_some_and(|d| d.dirty)
}

fn underlined(app: &PdfCraftApp) -> bool {
    app.defined_words(0) == [("ephemeral".to_string(), 2, 1)]
}

#[test]
fn defining_underlines_every_occurrence() {
    let mut h = harness(|_| {});
    define(&mut h);
    crate::support::wait_until(&mut h, "the underlines", |app| underlined(app) && !subjects(app).is_empty());
    assert_eq!(subjects(h.state()), ["Defined word: ephemeral"], "one underline annotation for the page");
    assert!(h.state().is_defined(0, "Ephemeral"));
    assert!(dirty(h.state()), "saved underlines are a change to the document");
}

#[test]
fn with_saving_off_the_document_is_untouched() {
    let mut h = harness(|ai| ai.underline.save = false);
    define(&mut h);
    crate::support::wait_until(&mut h, "the underlines", underlined);
    h.run_steps(4);
    assert!(subjects(h.state()).is_empty());
    assert!(!dirty(h.state()));
}

#[test]
fn undo_takes_back_the_underlines() {
    let mut h = harness(|_| {});
    define(&mut h);
    crate::support::wait_until(&mut h, "the underlines", |app| !subjects(app).is_empty());
    h.state_mut().undo();
    crate::support::wait_until(&mut h, "no underline annotations", |app| subjects(app).is_empty());
    crate::support::wait_until(&mut h, "no defined words", |app| app.defined_words(0).is_empty());
}

#[test]
fn clicking_an_underline_reopens_its_card() {
    let mut h = harness(|_| {});
    define(&mut h);
    crate::support::wait_until(&mut h, "the underlines", |app| underlined(app) && !subjects(app).is_empty());
    h.state_mut().define_popup = None;
    h.run_steps(2);
    // The second line's "Ephemeral": glyph 3 of it, the 24 glyphs of the first line before it.
    // The underlines changed the document, whose text the page reads again.
    crate::support::wait_until(&mut h, "the page text", |app| app.views[0].glyph_screen_rect(0, 24 + 3).is_some());
    let p = h.state().views[0].glyph_screen_rect(0, 24 + 3).expect("on screen").center();
    h.hover_at(p);
    h.run_steps(2);
    for pressed in [true, false] {
        h.input_mut().events.push(Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.step();
    }
    h.run_steps(3);
    assert_eq!(state(h.state()), Some(DefineState::Answer("Brief.".into())), "from the stored meaning");
    assert_eq!(h.state().define_popup.as_ref().map(|p| p.word()), Some("ephemeral"));
}

#[test]
fn underline_off_draws_and_adds_nothing() {
    let mut h = harness(|ai| ai.underline.on = false);
    define(&mut h);
    h.run_steps(6);
    assert!(subjects(h.state()).is_empty());
    assert!(h.state().defined_words(0).is_empty());
    assert!(!dirty(h.state()));
}
