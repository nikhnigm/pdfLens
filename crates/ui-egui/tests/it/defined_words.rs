//! Defined words: a defined word underlined wherever it appears, saved as annotations or on screen.

use egui::{Event, Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use pdfcraft_ai::{ProviderConfig, ProviderKind};
use pdfcraft_ui_egui::{DefineState, PdfCraftApp};

/// One 300×400 page: "ephemeral" on the first line and "Ephemeral" on the second.
fn fixture() -> Vec<u8> {
    pdf(&[&["It was an ephemeral joy.", "Ephemeral, then gone."]])
}

/// "Ephemeral" once on page 1, "Foucault" on pages 1 and 2.
fn book() -> Vec<u8> {
    pdf(&[&["Ephemeral fame met Foucault."], &["Critics read Foucault."]])
}

/// 300×400 pages showing `pages[i]`'s lines in 14 pt Helvetica from near the top, 30 pt apart.
fn pdf(pages: &[&[&str]]) -> Vec<u8> {
    let n = pages.len();
    let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", 4 + 2 * i)).collect();
    let mut objs = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        format!("<< /Type /Pages /Kids [{}] /Count {n} >>", kids.join(" ")),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
    ];
    for (i, lines) in pages.iter().enumerate() {
        objs.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 400] /Contents {} 0 R /Resources << /Font << /F1 3 0 R >> >> >>",
            5 + 2 * i
        ));
        let mut body = String::from("BT /F1 14 Tf 40 350 Td");
        for (j, line) in lines.iter().enumerate() {
            if j > 0 {
                body.push_str(" 0 -30 Td");
            }
            body.push_str(&format!(" ({line}) Tj"));
        }
        body.push_str(" ET");
        objs.push(format!("<< /Length {} >>\nstream\n{body}\nendstream", body.len()));
    }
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
    harness_on(fixture(), prefs)
}

/// The app on `bytes`, Define on, with `prefs` applied to the underline settings.
fn harness_on(bytes: Vec<u8>, prefs: impl FnOnce(&mut pdfcraft_ui_egui::AiPrefs) + 'static) -> Harness<'static, PdfCraftApp> {
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
        let mut app = PdfCraftApp::new();
        app.set_option("language", "en").unwrap();
        app.open_bytes("text.pdf", None, bytes).expect("opens");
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
    define_glyphs(h, 10, 18);
}

/// Defines glyphs `from` to `to` of page 1 and waits for the answer and its underlines.
fn define_glyphs(h: &mut Harness<'static, PdfCraftApp>, from: usize, to: usize) {
    // A word defined before changed the document, whose text the page then reads again.
    crate::support::wait_until(h, "the page text", |app| app.views[0].glyph_screen_rect(0, to).is_some());
    h.state_mut().define_popup = None;
    h.state_mut().views[0].select_text(0, from, to);
    h.run_steps(3);
    assert!(h.state_mut().execute("ai.define"));
    crate::support::wait_until(h, "the answer", |app| state(app) == Some(DefineState::Answer("Brief.".into())));
    crate::support::wait_until(h, "the scan", |app| !app.defined_scanning(0));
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

/// Defines "Foucault" and "Ephemeral" in [`book`].
fn define_both(h: &mut Harness<'static, PdfCraftApp>) {
    define_glyphs(h, 19, 26);
    define_glyphs(h, 0, 8);
    crate::support::wait_until(h, "both words", |app| app.defined_words(0).len() == 2);
}

/// With PDFCRAFT_DEFINE_SHOTS=<folder>, saves the window in both themes as `<name>-<theme>.png`, to
/// look at.
fn shots(h: &mut Harness<'static, PdfCraftApp>, name: &str) {
    let Ok(dir) = std::env::var("PDFCRAFT_DEFINE_SHOTS") else { return };
    let _gpu = crate::gpu();
    for theme in ["light", "dark"] {
        h.state_mut().set_option("theme", theme).unwrap();
        h.run_steps(3);
        h.render().unwrap().save(std::path::Path::new(&dir).join(format!("{name}-{theme}.png"))).unwrap();
    }
}

fn click_label(h: &mut Harness<'static, PdfCraftApp>, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(3);
}

#[test]
fn the_card_toggle_removes_and_restores() {
    let mut h = harness_on(book(), |_| {});
    define_glyphs(&mut h, 19, 26);
    crate::support::wait_until(&mut h, "the underlines", |app| app.defined_words(0) == [("foucault".to_string(), 2, 2)]);
    h.run_steps(2);
    shots(&mut h, "defined-card");
    click_label(&mut h, "Remove underline from all 2 \"Foucault\"");
    crate::support::wait_until(&mut h, "no words", |app| app.defined_words(0).is_empty());
    click_label(&mut h, "Underline every \"Foucault\"");
    crate::support::wait_until(&mut h, "the words back", |app| app.defined_words(0) == [("foucault".to_string(), 2, 2)]);
}

#[test]
fn the_list_shows_words_and_removes_them() {
    let mut h = harness_on(book(), |_| {});
    define_both(&mut h);
    h.state_mut().define_popup = None;
    click_label(&mut h, "Defined words");
    assert!(h.query_by_label("foucault").is_some() && h.query_by_label("ephemeral").is_some());
    assert!(h.query_by_label("2 on 2 pages").is_some());
    assert!(h.query_by_label("1 on page 1").is_some());
    h.get_by_label("ephemeral").hover();
    h.run_steps(2);
    shots(&mut h, "defined-list");
    click_label(&mut h, "Remove \"foucault\"");
    crate::support::wait_until(&mut h, "one word", |app| app.defined_words(0).len() == 1);
    h.run_steps(2);
    assert!(h.query_by_label("foucault").is_none());
    click_label(&mut h, "Remove all");
    crate::support::wait_until(&mut h, "no words", |app| app.defined_words(0).is_empty());
    h.run_steps(2);
    assert!(h.query_by_label_contains("No words underlined yet.").is_some());
}

#[test]
fn the_list_footer_says_where_underlines_live() {
    for (save, footer) in [(true, "Saved in the PDF on Ctrl+S"), (false, "Shown in PdfLens only")] {
        let mut h = harness(move |ai| ai.underline.save = save);
        define(&mut h);
        h.state_mut().define_popup = None;
        click_label(&mut h, "Defined words");
        assert!(h.query_by_label(footer).is_some(), "{footer}");
    }
}

#[test]
fn a_locked_file_shows_underlines_on_screen_only() {
    // Every permission but adding and changing comments (bit 6).
    let locked = crate::editing::encrypted(fixture(), pdfcraft_cos::Algorithm::Aes256, "", "owner", -1 ^ 32);
    let mut h = harness_on(locked, |_| {});
    define(&mut h);
    crate::support::wait_until(&mut h, "the underlines", underlined);
    assert!(subjects(h.state()).is_empty());
    h.state_mut().define_popup = None;
    click_label(&mut h, "Defined words");
    assert!(h.query_by_label("Shown in PdfLens only — this file can't be changed").is_some());
}

#[test]
fn removing_with_saving_off_can_be_undone_from_the_notice() {
    let mut h = harness(|ai| ai.underline.save = false);
    define(&mut h);
    crate::support::wait_until(&mut h, "the underlines", underlined);
    h.state_mut().define_popup = None;
    click_label(&mut h, "Defined words");
    click_label(&mut h, "Remove all");
    crate::support::wait_until(&mut h, "no words", |app| app.defined_words(0).is_empty());
    click_label(&mut h, "Undo");
    crate::support::wait_until(&mut h, "the words back", underlined);
}

#[test]
fn a_row_jumps_to_the_next_occurrence() {
    let mut h = harness_on(book(), |_| {});
    define_both(&mut h);
    h.state_mut().define_popup = None;
    click_label(&mut h, "Defined words");
    assert_eq!(h.state().views[0].current, 0);
    click_label(&mut h, "foucault");
    crate::support::wait_until(&mut h, "page 2", |app| app.views[0].current == 1);
    click_label(&mut h, "Defined words");
    click_label(&mut h, "foucault");
    crate::support::wait_until(&mut h, "page 1", |app| app.views[0].current == 0);
}

#[test]
fn save_as_of_an_untitled_document_keeps_its_on_screen_words() {
    let mut h = harness(|ai| ai.underline.save = false);
    define(&mut h);
    crate::support::wait_until(&mut h, "the underlines", underlined);
    let out = std::env::temp_dir().join(format!("pdfcraft-defined-save-as-{}.pdf", std::process::id()));
    h.state_mut().save_override = Some(out.to_string_lossy().into_owned());
    assert!(h.state_mut().save_active(pdfcraft_ui_egui::SaveTarget::As));
    let prefs: serde_json::Value = serde_json::from_str(&h.state().persist()).expect("json");
    let remembered = prefs["defined_words"].to_string();
    let _ = std::fs::remove_file(&out);
    assert!(remembered.contains("pdfcraft-defined-save-as-") && remembered.contains("ephemeral"), "{remembered}");
}

#[test]
fn tapping_an_underline_reopens_its_card() {
    let mut h = harness(|_| {});
    define(&mut h);
    crate::support::wait_until(&mut h, "the underlines", |app| underlined(app) && !subjects(app).is_empty());
    h.state_mut().define_popup = None;
    crate::support::wait_until(&mut h, "the page text", |app| app.views[0].glyph_screen_rect(0, 24 + 3).is_some());
    let p = h.state().views[0].glyph_screen_rect(0, 24 + 3).expect("on screen").center();
    crate::support::input::touch_tap(&mut h, p);
    assert_eq!(h.state().define_popup.as_ref().map(|p| p.word()), Some("ephemeral"));
}

#[test]
fn an_answer_underlines_its_own_document_after_another_tab_closes() {
    let mut h = harness_on(book(), |_| {});
    h.state_mut().open_bytes("text.pdf", None, fixture()).expect("opens");
    h.run_steps(4);
    crate::support::settle(&mut h);
    assert_eq!(h.state().active, Some(1));
    crate::support::wait_until(&mut h, "the page text", |app| app.views[1].glyph_screen_rect(0, 18).is_some());
    h.state_mut().views[1].select_text(0, 10, 18);
    h.run_steps(2);
    assert!(h.state_mut().execute("ai.define"));
    // The book's tab closes before the answer is read: the card's document is now the first tab.
    h.state_mut().close_tab(0);
    crate::support::wait_until(&mut h, "the answer", |app| state(app) == Some(DefineState::Answer("Brief.".into())));
    crate::support::wait_until(&mut h, "the underlines", |app| underlined(app) && !subjects(app).is_empty());
}

#[test]
fn a_word_defined_before_switching_tabs_is_saved_in_its_own_file() {
    let mut h = harness_on(book(), |_| {});
    h.state_mut().open_bytes("text.pdf", None, fixture()).expect("opens");
    h.run_steps(4);
    crate::support::settle(&mut h);
    crate::support::wait_until(&mut h, "the page text", |app| app.views[1].glyph_screen_rect(0, 18).is_some());
    h.state_mut().views[1].select_text(0, 10, 18);
    h.run_steps(2);
    assert!(h.state_mut().execute("ai.define"));
    crate::support::wait_until(&mut h, "the answer", |app| state(app) == Some(DefineState::Answer("Brief.".into())));
    // Another tab comes to the front before the word is written.
    h.state_mut().active = Some(0);
    h.run_steps(8);
    let annotations = |app: &PdfCraftApp, i: usize| app.session.get(app.views[i].id).map_or(0, |d| d.info.annotations.len());
    assert_eq!(annotations(h.state(), 0), 0, "nothing written into the other file");
    h.state_mut().active = Some(1);
    crate::support::wait_until(&mut h, "the underline saved in its own file", |app| annotations(app, 1) == 1);
}
