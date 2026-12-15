//! Ask: the panel where the user talks with their own AI provider about the document. Every test
//! uses a custom command, so nothing reaches Claude or Codex.

use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use pdfcraft_ai::ask::Role;
use pdfcraft_ai::{ProviderConfig, ProviderKind};
use pdfcraft_ui_egui::{AskChoice, AskItem, AskWaiting, Dialog, PdfCraftApp};

/// Two 300×1400 pages of Helvetica text (too tall to show both at once), with a permanent /ID.
fn fixture() -> Vec<u8> {
    fixture_saying("It was an ephemeral joy. Then it was gone.")
}

/// [`fixture`] with other words on its first page: the same document (`/ID`), edited.
fn fixture_saying(first: &str) -> Vec<u8> {
    let page = |body: &str| format!("BT /F1 14 Tf 40 1300 Td ({body}) Tj ET");
    let (a, b) = (page(first), page("The second page says goodbye."));
    let objs = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R 6 0 R] /Count 2 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 1400] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_string(),
        format!("<< /Length {} >>\nstream\n{a}\nendstream", a.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 1400] /Contents 7 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_string(),
        format!("<< /Length {} >>\nstream\n{b}\nendstream", b.len()),
    ];
    build(&objs, Some("A5C0FFEE"))
}

/// One page that draws nothing: a scanned document before OCR.
fn blank() -> Vec<u8> {
    let objs = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 400] /Contents 4 0 R >>".to_string(),
        "<< /Length 0 >>\nstream\n\nendstream".to_string(),
    ];
    build(&objs, None)
}

fn build(objs: &[String], id: Option<&str>) -> Vec<u8> {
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
    let id = id.map(|i| format!(" /ID [<{i}> <{i}>]")).unwrap_or_default();
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R{id} >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1).as_bytes());
    out
}

/// An `n`-page document whose page `i` (0-based) says `text(i)`.
fn many_pages(n: usize, text: impl Fn(usize) -> String) -> Vec<u8> {
    let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", 4 + 2 * i)).collect();
    let mut objs = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        format!("<< /Type /Pages /Kids [{}] /Count {n} >>", kids.join(" ")),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
    ];
    for i in 0..n {
        let body = format!("BT /F1 12 Tf 40 700 Td ({}) Tj ET", text(i));
        objs.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /Contents {} 0 R /Resources << /Font << /F1 3 0 R >> >> >>",
            5 + 2 * i
        ));
        objs.push(format!("<< /Length {} >>\nstream\n{body}\nendstream", body.len()));
    }
    build(&objs, Some("B16D0C"))
}

/// Forty pages about the weather; page 30 (1-based) also names Anil, page 25 says "ephemeral".
fn long_document() -> Vec<u8> {
    many_pages(40, |i| match i {
        29 => "Page talks about the weather. Anil was her brother.".to_owned(),
        24 => "Page talks about the weather. An ephemeral storm.".to_owned(),
        _ => format!("Page {i} talks about the weather today."),
    })
}

/// The last answer in view 0 (the echo provider's copy of the prompt).
fn last_answer(app: &PdfCraftApp) -> String {
    turns(app).into_iter().rev().find(|(r, _)| *r == Role::Assistant).map(|t| t.1).unwrap_or_default()
}

/// A provider that prints back the prompt it was given.
fn echo() -> String {
    if cfg!(windows) { "cmd /C more".into() } else { "cat".into() }
}

/// A provider that fails.
fn fail_command() -> String {
    if cfg!(windows) { "cmd /C exit 3".into() } else { "sh -c \"exit 3\"".into() }
}

/// A provider that takes a few seconds.
fn slow_echo() -> String {
    if cfg!(windows) { "cmd /C ping -n 6 127.0.0.1 >nul & more".into() } else { "sh -c \"sleep 5; cat\"".into() }
}

fn harness_with(pdf: Vec<u8>, command: String, on: bool, notice: bool, dir: Option<std::path::PathBuf>) -> Harness<'static, PdfCraftApp> {
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(move |_cc| {
        let mut app = PdfCraftApp::new();
        app.set_option("language", "en").unwrap();
        app.set_ai_cache_dir(dir);
        app.open_bytes("text.pdf", None, pdf).expect("opens");
        app.ai.enabled = on;
        app.ai.ask_notice = notice;
        app.ai.provider = ProviderConfig { kind: ProviderKind::Custom, custom: command, ..ProviderConfig::default() };
        app
    });
    h.run_steps(4);
    crate::support::settle(&mut h);
    h
}

fn harness() -> Harness<'static, PdfCraftApp> {
    harness_with(fixture(), echo(), true, false, None)
}

fn open(h: &mut Harness<'static, PdfCraftApp>) {
    assert!(h.state_mut().execute("ask.toggle"));
    h.run_steps(3);
}

/// The questions and answers in view 0.
fn turns(app: &PdfCraftApp) -> Vec<(Role, String)> {
    app.ask_state(0).map(|s| s.turns().into_iter().map(|t| (t.role, t.text)).collect()).unwrap_or_default()
}

fn answers(app: &PdfCraftApp) -> usize {
    turns(app).iter().filter(|(r, _)| *r == Role::Assistant).count()
}

fn ask(h: &mut Harness<'static, PdfCraftApp>, q: &str) {
    h.state_mut().ask_send(0, q);
    h.run_steps(2);
}

fn wait_answers(h: &mut Harness<'static, PdfCraftApp>, n: usize) {
    crate::support::wait_until(h, "the answer", |app| answers(app) >= n && app.ask_state(0).is_some_and(|s| s.running.is_none()));
}

fn temp_dir(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("pdfcraft-ask-ui-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn ask_toggle_opens_and_closes_panel() {
    let mut h = harness();
    open(&mut h);
    assert!(h.state().ask_open());
    assert!(h.query_by_label("Ask about this document").is_some());
    assert!(h.state_mut().execute("ask.toggle"));
    h.run_steps(2);
    assert!(!h.state().ask_open());
}

#[test]
fn top_bar_icon_opens_panel() {
    let mut h = harness();
    h.get_by_label("Ask").click();
    h.run_steps(3);
    assert!(h.state().ask_open());
}

#[test]
fn ask_toggle_shortcut_is_ctrl_shift_a() {
    let mut h = harness();
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::A);
    h.run_steps(3);
    assert!(h.state().ask_open());
}

#[test]
fn ai_off_shows_empty_state() {
    let mut h = harness_with(fixture(), echo(), false, false, None);
    open(&mut h);
    assert!(h.query_by_label("Ask needs an AI provider").is_some());
    h.get_by_label("Open Preferences").click();
    h.run_steps(2);
    assert_eq!(h.state().dialog, Some(Dialog::Preferences));
}

#[test]
fn scanned_document_shows_run_ocr() {
    let mut h = harness_with(blank(), echo(), true, false, None);
    open(&mut h);
    crate::support::wait_until(&mut h, "the text read", |app| app.ask_state(0).is_some_and(|s| matches!(s.text, pdfcraft_ui_egui::AskText::Empty)));
    h.run_steps(2);
    assert!(h.query_by_label("This document has no text yet").is_some());
    assert!(h.query_by_label("Run OCR").is_some());
}

#[test]
fn empty_conversation_offers_starters_and_tab_fills_suggestion() {
    let mut h = harness();
    open(&mut h);
    for chip in ["Summarise", "Key points", "Find…", "Explain this page"] {
        assert!(h.query_by_label(chip).is_some(), "{chip}");
    }
    assert_eq!(h.state().ask_suggestion(0), Some("Summarise this document"));
    h.run_steps(2);
    h.key_press(Key::Tab);
    h.run_steps(2);
    assert_eq!(h.state().ask_state(0).unwrap().draft, "Summarise this document");
}

#[test]
fn starter_chips_fill_or_send() {
    let mut h = harness();
    open(&mut h);
    h.get_by_label("Find…").click();
    h.run_steps(2);
    assert_eq!(h.state().ask_state(0).unwrap().draft, "Find ");
    h.state_mut().ask_state_for_tests(0).unwrap().draft.clear();
    h.run_steps(1);
    h.get_by_label("Key points").click();
    h.run_steps(2);
    assert_eq!(turns(h.state()).first().map(|t| t.1.as_str()), Some("List the key points of this document."));
}

#[test]
fn enter_sends_and_shift_enter_adds_newline() {
    let mut h = harness();
    open(&mut h);
    h.run_steps(2);
    h.state_mut().ask_state_for_tests(0).unwrap().draft = "one".into();
    h.state_mut().ask_state_for_tests(0).unwrap().focus_input = true;
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::SHIFT, Key::Enter);
    h.run_steps(1);
    assert!(h.state().ask_state(0).unwrap().draft.contains('\n'), "Shift+Enter keeps the draft");
    h.key_press(Key::Enter);
    h.run_steps(2);
    assert_eq!(h.state().ask_state(0).unwrap().draft, "");
    assert_eq!(turns(h.state()).iter().filter(|t| t.0 == Role::User).count(), 1);
}

#[test]
fn first_send_shows_notice_with_size_then_sends() {
    let mut h = harness_with(fixture(), echo(), true, true, None);
    open(&mut h);
    ask(&mut h, "What is it about?");
    crate::support::wait_until(&mut h, "the notice", |app| app.ask_state(0).is_some_and(|s| s.waiting == Some(AskWaiting::Notice)));
    h.run_steps(2);
    assert!(h.query_by_label_contains("tokens").is_some());
    assert!(h.query_by_label("Send this document to Custom?").is_some());
    assert_eq!(answers(h.state()), 0, "nothing sent before the OK");
    // The notice's Send, above the input's.
    h.get_all_by_label("Send").next().unwrap().click();
    wait_answers(&mut h, 1);
    let answer = turns(h.state()).last().unwrap().1.clone();
    assert!(answer.contains("<page n=\"1\">") && answer.contains("ephemeral"), "{answer}");
}

#[test]
fn notice_shown_once_per_document_per_session() {
    let mut h = harness_with(fixture(), echo(), true, true, None);
    open(&mut h);
    ask(&mut h, "One?");
    crate::support::wait_until(&mut h, "the notice", |app| app.ask_state(0).is_some_and(|s| s.waiting == Some(AskWaiting::Notice)));
    h.state_mut().ask_notice_ok(0);
    wait_answers(&mut h, 1);
    ask(&mut h, "Two?");
    assert_ne!(h.state().ask_state(0).unwrap().waiting, Some(AskWaiting::Notice));
    wait_answers(&mut h, 2);
}

#[test]
fn notice_off_in_prefs_sends_directly() {
    let mut h = harness();
    open(&mut h);
    ask(&mut h, "Anything?");
    wait_answers(&mut h, 1);
}

#[test]
fn stop_keeps_question_and_ends_the_run() {
    let mut h = harness_with(fixture(), slow_echo(), true, false, None);
    open(&mut h);
    ask(&mut h, "Slow?");
    crate::support::wait_until(&mut h, "running", |app| app.ask_state(0).is_some_and(|s| s.running.is_some()));
    h.state_mut().ask_stop(0);
    h.run_steps(2);
    let s = h.state().ask_state(0).unwrap();
    assert!(s.running.is_none());
    assert_eq!(turns(h.state()).len(), 1, "the question stays");
}

#[test]
fn retry_replaces_last_answer() {
    let mut h = harness();
    open(&mut h);
    ask(&mut h, "Again?");
    wait_answers(&mut h, 1);
    h.state_mut().ask_retry(0);
    h.run_steps(2);
    wait_answers(&mut h, 1);
    assert_eq!(turns(h.state()).len(), 2, "one question, one answer");
}

#[test]
fn provider_error_shows_inline_with_retry() {
    let mut h = harness_with(fixture(), fail_command(), true, false, None);
    open(&mut h);
    ask(&mut h, "Fail?");
    crate::support::wait_until(&mut h, "the error", |app| app.ask_state(0).is_some_and(|s| s.error.is_some()));
    h.run_steps(2);
    assert_eq!(answers(h.state()), 0, "no answer stored");
    assert!(h.query_by_label("Retry").is_some());
}

#[test]
fn conversation_restored_after_reopen() {
    let dir = temp_dir("restore");
    {
        let mut h = harness_with(fixture(), echo(), true, false, Some(dir.clone()));
        open(&mut h);
        ask(&mut h, "Remember me?");
        wait_answers(&mut h, 1);
    }
    let mut h = harness_with(fixture(), echo(), true, false, Some(dir.clone()));
    open(&mut h);
    crate::support::wait_until(&mut h, "restored", |app| answers(app) == 1);
    assert_eq!(turns(h.state()).first().map(|t| t.1.as_str()), Some("Remember me?"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn document_changed_while_closed_shows_refresh_banner() {
    let dir = temp_dir("changed-closed");
    {
        let mut h = harness_with(fixture(), echo(), true, false, Some(dir.clone()));
        open(&mut h);
        ask(&mut h, "Remember me?");
        wait_answers(&mut h, 1);
    }
    // Edited elsewhere, then opened again: the provider's copy is out of date.
    let mut h = harness_with(fixture_saying("It was a lasting joy."), echo(), true, false, Some(dir.clone()));
    open(&mut h);
    crate::support::wait_until(&mut h, "restored", |app| answers(app) == 1);
    h.run_steps(2);
    assert_eq!(h.state().ask_state(0).unwrap().banner, Some(pdfcraft_ui_egui::AskBanner::Changed));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn too_large_document_reads_visible_pages_and_says_so() {
    let mut h = harness();
    // Under the whole document (19 tokens), over its first page (11).
    h.state_mut().set_ask_limit_for_tests(15);
    open(&mut h);
    ask(&mut h, "Large?");
    wait_answers(&mut h, 1);
    let s = h.state().ask_state(0).unwrap();
    assert!(s.items.iter().any(|i| matches!(i, AskItem::Note(n) if n.contains("too large"))), "{:?}", s.items);
}

#[test]
fn too_large_question_finds_a_far_page() {
    let mut h = harness_with(long_document(), echo(), true, false, None);
    h.state_mut().set_ask_limit_for_tests(150);
    open(&mut h);
    ask(&mut h, "Who is Anil?");
    wait_answers(&mut h, 1);
    let prompt = last_answer(h.state());
    assert!(prompt.contains("<page n=\"30\">"), "{prompt}");
    assert!(prompt.contains("\"anil\" appears on 1 page: 30."), "{prompt}");
    let s = h.state().ask_state(0).unwrap();
    assert!(s.items.iter().any(|i| matches!(i, AskItem::Note(n) if n.contains("mention your question"))), "{:?}", s.items);
}

#[test]
fn quote_sends_its_page() {
    let mut h = harness_with(long_document(), echo(), true, false, None);
    h.state_mut().set_ask_limit_for_tests(150);
    open(&mut h);
    // Words on every page find nothing: only the quote's page brings page 25.
    h.state_mut().ask_quote(0, "talks about the weather", 24);
    ask(&mut h, "Why?");
    wait_answers(&mut h, 1);
    let prompt = last_answer(h.state());
    assert!(prompt.contains("<page n=\"25\">"), "{prompt}");
}

#[test]
fn retry_keeps_the_quote_page() {
    let mut h = harness_with(long_document(), echo(), true, false, None);
    h.state_mut().set_ask_limit_for_tests(150);
    open(&mut h);
    h.state_mut().ask_quote(0, "talks about the weather", 24);
    ask(&mut h, "Why?");
    wait_answers(&mut h, 1);
    h.state_mut().ask_retry(0);
    h.run_steps(2);
    wait_answers(&mut h, 1);
    let prompt = last_answer(h.state());
    assert!(prompt.contains("<page n=\"25\">"), "{prompt}");
}

#[test]
fn notice_size_is_worked_out_only_while_the_notice_shows() {
    // Working out what a large document sends searches every page: not on every frame.
    let mut h = harness_with(long_document(), echo(), true, false, None);
    h.state_mut().set_ask_limit_for_tests(150);
    open(&mut h);
    crate::support::settle(&mut h);
    assert_eq!(h.state().ask_notice_size(0), None);
}

#[test]
fn failed_question_keeps_no_pages_and_retry_keeps_one_note() {
    let mut h = harness_with(long_document(), fail_command(), true, false, None);
    h.state_mut().set_ask_limit_for_tests(150);
    open(&mut h);
    ask(&mut h, "Who is Anil?");
    crate::support::wait_until(&mut h, "the error", |app| app.ask_state(0).is_some_and(|s| s.error.is_some()));
    assert!(h.state().ask_state(0).unwrap().pages_read.is_empty(), "nothing reached the provider");
    h.state_mut().ask_retry(0);
    h.run_steps(2);
    crate::support::wait_until(&mut h, "the error", |app| app.ask_state(0).is_some_and(|s| s.error.is_some() && s.running.is_none()));
    let notes = h.state().ask_state(0).unwrap().items.iter().filter(|i| matches!(i, AskItem::Note(_))).count();
    assert_eq!(notes, 1, "{:?}", h.state().ask_state(0).unwrap().items);
}

#[test]
fn document_change_shows_refresh_banner() {
    let mut h = harness();
    open(&mut h);
    ask(&mut h, "Before?");
    wait_answers(&mut h, 1);
    h.state_mut().views[0].selected = [1].into_iter().collect();
    assert!(h.state_mut().execute("page.delete"));
    crate::support::wait_until(&mut h, "the banner", |app| app.ask_state(0).is_some_and(|s| s.banner.is_some()));
    h.run_steps(2);
    assert!(h.query_by_label("Refresh context").is_some());
}

#[test]
fn clicking_page_link_jumps_to_page() {
    let mut h = harness();
    open(&mut h);
    ask(&mut h, "See p. 2 please");
    wait_answers(&mut h, 1);
    h.run_steps(2);
    h.get_all_by_label("p. 2").last().unwrap().click();
    crate::support::wait_until(&mut h, "page 2", |app| app.views[0].current == 1);
}

#[test]
fn switching_provider_adds_switch_line() {
    let mut h = harness();
    open(&mut h);
    ask(&mut h, "First?");
    wait_answers(&mut h, 1);
    h.state_mut().ask_choose(0, AskChoice { provider: ProviderKind::Claude, model: "sonnet".into(), effort: None });
    let s = h.state().ask_state(0).unwrap();
    assert!(s.items.iter().any(|i| matches!(i, AskItem::Note(n) if n.starts_with("Switched to Claude · sonnet"))));
    assert_eq!(h.state().ai.ask_choices.get("claude").map(|c| c.0.as_str()), Some("sonnet"));
}

#[test]
fn picker_lists_providers_without_full_access() {
    let mut h = harness();
    open(&mut h);
    h.get_by_label_contains("Custom").click();
    h.run_steps(3);
    for name in ["Claude", "Codex", "Favourites"] {
        assert!(h.query_all_by_label(name).next().is_some(), "{name}");
    }
    assert!(h.query_by_label("Full access").is_none());
}

#[test]
fn context_menu_ask_in_chat_quotes_selection() {
    let mut h = harness();
    h.state_mut().views[0].select_text(0, 10, 18);
    h.run_steps(3);
    h.state_mut().ask_quote_selection(0);
    h.run_steps(3);
    assert!(h.state().ask_open());
    assert_eq!(h.state().ask_state(0).unwrap().quote, Some(("ephemeral".to_owned(), 0)));
    assert_eq!(h.state().ask_suggestion(0), Some("Explain this passage"));
}

#[test]
fn quote_sent_with_question_and_chip_removes() {
    let mut h = harness();
    h.state_mut().views[0].select_text(0, 10, 18);
    h.run_steps(3);
    h.state_mut().ask_quote_selection(0);
    h.run_steps(3);
    h.get_by_label("Remove quote").click();
    h.run_steps(2);
    assert_eq!(h.state().ask_state(0).unwrap().quote, None);
    h.state_mut().ask_quote_selection(0);
    ask(&mut h, "Meaning?");
    wait_answers(&mut h, 1);
    assert!(turns(h.state()).last().unwrap().1.contains("> ephemeral"));
}

#[test]
fn clear_asks_then_deletes_conversation_and_store() {
    let dir = temp_dir("clear");
    let mut h = harness_with(fixture(), echo(), true, false, Some(dir.clone()));
    open(&mut h);
    ask(&mut h, "Keep?");
    wait_answers(&mut h, 1);
    h.run_steps(2);
    h.get_by_label("Clear conversation").click();
    h.run_steps(3);
    assert!(h.state().ask_state(0).unwrap().confirm_clear, "the trash asks first");
    assert!(h.query_by_label("Clear this conversation?").is_some());
    h.get_by_label("Cancel").click();
    h.run_steps(2);
    assert_eq!(turns(h.state()).len(), 2);
    h.get_by_label("Clear conversation").click();
    h.run_steps(2);
    h.get_by_label("Clear").click();
    h.run_steps(2);
    assert!(turns(h.state()).is_empty());
    assert!(h.state().ask_state(0).unwrap().session.is_none());
    assert_eq!(h.state_mut().ask_saved_count(), 0);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn delete_all_conversations() {
    let dir = temp_dir("all");
    let mut h = harness_with(fixture(), echo(), true, false, Some(dir.clone()));
    open(&mut h);
    ask(&mut h, "Keep?");
    wait_answers(&mut h, 1);
    assert_eq!(h.state_mut().ask_saved_count(), 1);
    h.state_mut().ask_clear_all();
    assert_eq!(h.state_mut().ask_saved_count(), 0);
    assert!(turns(h.state()).is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn picker_keeps_its_size_while_open() {
    // Its dividers once took the height left from the frame before, so the popup grew every frame
    // until it covered the window.
    let mut h = harness();
    h.state_mut().ask_choose(0, AskChoice { provider: ProviderKind::Claude, model: "haiku".into(), effort: None });
    open(&mut h);
    h.get_by_label("Choose model").click();
    h.run_steps(3);
    let first = h.get_all_by_label("Favourites").next().expect("the rail").rect();
    h.run_steps(10);
    assert_eq!(h.get_all_by_label("Favourites").next().expect("the rail").rect(), first);
    if let Ok(dir) = std::env::var("PDFCRAFT_ASK_SHOTS") {
        let _gpu = crate::gpu();
        h.render().unwrap().save(std::path::Path::new(&dir).join("ask-picker.png")).unwrap();
    }
}

#[test]
fn picker_model_names_line_up_on_the_left() {
    // Each row's button is wider than its text, which was centred, so shorter names sat further in.
    let mut h = harness();
    h.state_mut().ask_choose(0, AskChoice { provider: ProviderKind::Claude, model: "haiku".into(), effort: None });
    open(&mut h);
    h.get_by_label("Choose model").click();
    h.run_steps(3);
    let rows: Vec<egui::Rect> = ["Sonnet", "Opus"].iter().map(|m| h.get_all_by_label_contains(m).next().expect("a model row").rect()).collect();
    let _gpu = crate::gpu();
    let pixels = h.render().unwrap();
    // Where the first dark pixel of the row's text is.
    let ink = |r: &egui::Rect| {
        (r.left() as u32..r.right() as u32)
            .find(|&x| (r.top() as u32..r.bottom() as u32).any(|y| pixels.get_pixel(x, y).0[..3].iter().all(|&c| c < 110)))
    };
    let (sonnet, opus) = (ink(&rows[0]).expect("Sonnet is drawn"), ink(&rows[1]).expect("Opus is drawn"));
    assert!(sonnet.abs_diff(opus) <= 1, "Sonnet starts at x={sonnet}, Opus at x={opus}");
}
