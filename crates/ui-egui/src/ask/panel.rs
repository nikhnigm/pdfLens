//! Drawing the Ask panel: header, states, thread, notice, quote chip and input.

use egui::{CornerRadius, Key, Modifiers, RichText, Stroke, vec2};
use pdfcraft_ai::ask::Role;

use super::{Banner, Item, TextState, Waiting, picker};
use crate::PdfCraftApp;
use crate::theme::{self, Tokens};
use crate::widgets::icons;

/// The starter chips: label, and the question they send (`None` fills the input instead).
const STARTERS: [(&str, Option<&str>); 4] = [
    ("Summarise", Some("Summarise this document.")),
    ("Key points", Some("List the key points of this document.")),
    ("Find…", None),
    ("Explain this page", Some("")),
];

/// What a click in the panel asks for, applied after drawing.
enum Act {
    Close,
    Clear,
    ConfirmClear,
    CancelClear,
    Send,
    Ask(String),
    FillDraft(&'static str),
    NoticeOk,
    NoticeCancel,
    Stop,
    Retry,
    Refresh,
    GoTo(usize),
    Preferences,
    Ocr,
    Choose(super::AskChoice),
    DropQuote,
}

/// The mode bar's Ask button, lit while the panel is open.
pub(crate) fn top_bar_button(app: &mut PdfCraftApp, ui: &mut egui::Ui) {
    let tip = crate::commands::command_tip(ui.ctx(), tl!("Ask ({key})"), "ask.toggle");
    let r = icons::labeled_button(ui, "messages-square", 32.0, app.ask_open(), tl!("Ask"), &tip);
    if r.clicked() {
        app.toggle_ask();
    }
}

fn empty_state(ui: &mut egui::Ui, t: &Tokens, icon: &str, title: &str, body: &str) {
    ui.add_space(40.0);
    ui.vertical_centered(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(28.0, 28.0), egui::Sense::hover());
        icons::paint(ui, rect, icon, 28.0, t.text_muted);
        ui.add_space(8.0);
        ui.label(RichText::new(title).font(theme::semibold(15.0)).color(t.text));
        ui.add_space(4.0);
        ui.add(egui::Label::new(RichText::new(body).font(theme::regular(13.0)).color(t.text_muted)).wrap());
        ui.add_space(12.0);
    });
}

/// Draws the Ask panel for view `index`.
pub(crate) fn show(app: &mut PdfCraftApp, index: usize, ui: &mut egui::Ui) {
    let t = Tokens::get(ui.ctx());
    let mut acts: Vec<Act> = Vec::new();
    let enabled = app.ai.enabled && !cfg!(target_arch = "wasm32");
    let page_count = app.views.get(index).and_then(|v| app.session.get(v.id)).map_or(0, |d| d.info.pages.len());
    let current = app.views.get(index).map_or(0, |v| v.current);
    let notice_size = app.ask_notice_size(index);
    let suggestion = app.ask_suggestion(index);
    let doc_name = app.views.get(index).and_then(|v| app.session.get(v.id)).map(|d| d.name.clone()).unwrap_or_default();
    let mut prefs = std::mem::take(&mut app.ai);
    let Some(s) = app.ask_state_mut(index) else {
        app.ai = prefs;
        return;
    };
    egui::Frame::NONE.fill(t.panel).inner_margin(egui::Margin { left: 14, right: 12, top: 12, bottom: 10 }).stroke(Stroke::new(1.0, t.divider)).show(
        ui,
        |ui| {
            ui.set_min_size(ui.available_size());
            // Header.
            ui.horizontal(|ui| {
                ui.label(RichText::new(tl!("Ask")).font(theme::semibold(15.0)).color(t.text));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icons::button(ui, "x", 26.0, false, tl!("Close")).clicked() {
                        acts.push(Act::Close);
                    }
                    if !s.is_empty() && icons::button(ui, "trash-2", 26.0, false, tl!("Clear conversation")).clicked() {
                        acts.push(Act::Clear);
                    }
                });
            });
            ui.add_space(6.0);
            if !enabled {
                if cfg!(target_arch = "wasm32") {
                    empty_state(ui, &t, "settings", tl!("Ask needs the desktop app"), "");
                } else {
                    empty_state(ui, &t, "settings", tl!("Ask needs an AI provider"), tl!("Turn on AI and choose Claude, Codex or a custom command."));
                    ui.vertical_centered(|ui| {
                        if crate::widgets::pill_button(ui, tl!("Open Preferences"), true).clicked() {
                            acts.push(Act::Preferences);
                        }
                    });
                }
                return;
            }
            if matches!(s.text, TextState::Empty) {
                empty_state(
                    ui,
                    &t,
                    "scan-text",
                    tl!("This document has no text yet"),
                    tl!("It looks scanned. Run OCR to make its text readable, then ask."),
                );
                ui.vertical_centered(|ui| {
                    if crate::widgets::pill_button(ui, tl!("Run OCR"), true).clicked() {
                        acts.push(Act::Ocr);
                    }
                });
                return;
            }
            if s.banner == Some(Banner::Changed) {
                egui::Frame::NONE.fill(t.accent_soft).corner_radius(CornerRadius::same(8)).inner_margin(8).show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(tl!("Document changed since Ask read it.")).font(theme::regular(12.5)).color(t.text));
                        if ui.link(tl!("Refresh context")).clicked() {
                            acts.push(Act::Refresh);
                        }
                    });
                });
                ui.add_space(6.0);
            }
            // The input's height is reserved below the thread.
            let input_h = 128.0 + if s.quote.is_some() { 56.0 } else { 0.0 };
            let thread_h = (ui.available_height() - input_h).max(80.0);
            egui::ScrollArea::vertical().max_height(thread_h).auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
                ui.set_width(ui.available_width());
                if s.is_empty() && s.waiting.is_none() {
                    empty_state(
                        ui,
                        &t,
                        "messages-square",
                        tl!("Ask about this document"),
                        tl!("Questions, summaries, finding things. Ask doesn't change the document."),
                    );
                    ui.horizontal_wrapped(|ui| {
                        for (label, question) in STARTERS {
                            if crate::widgets::pill_button(ui, tl!(label), false).clicked() {
                                acts.push(match question {
                                    None => Act::FillDraft("Find "),
                                    Some("") => Act::Ask(crate::i18n::fmt(
                                        "Explain page {n} of this document.",
                                        &[("n", &current.saturating_add(1).to_string())],
                                    )),
                                    Some(q) => Act::Ask(q.to_owned()),
                                });
                            }
                        }
                    });
                }
                let last_answer = s.items.iter().rposition(|i| matches!(i, Item::Turn(t) if t.role == Role::Assistant));
                for (n, item) in s.items.iter().enumerate() {
                    match item {
                        Item::Note(note) => {
                            ui.add(egui::Label::new(RichText::new(note).font(theme::regular(12.0)).italics().color(t.text_muted)).wrap());
                        }
                        Item::Turn(turn) if turn.role == Role::User => {
                            ui.with_layout(egui::Layout::top_down(egui::Align::Max), |ui| {
                                egui::Frame::NONE
                                    .fill(t.accent_soft)
                                    .corner_radius(CornerRadius::same(10))
                                    .inner_margin(egui::Margin::symmetric(10, 7))
                                    .show(ui, |ui| {
                                        ui.set_max_width(ui.available_width() * 0.85);
                                        if let Some(q) = &turn.quote {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(format!("“{q}”")).font(theme::regular(12.0)).italics().color(t.text_muted),
                                                )
                                                .truncate(),
                                            );
                                        }
                                        ui.add(egui::Label::new(RichText::new(&turn.text).font(theme::regular(13.5)).color(t.text)).wrap());
                                    });
                            });
                        }
                        Item::Turn(turn) => {
                            let blocks = super::markdown::parse(&turn.text, page_count);
                            if let Some(p) = super::markdown::show(ui, &blocks, &t) {
                                acts.push(Act::GoTo(p));
                            }
                            let streaming = s.running.is_some() && Some(n) == last_answer;
                            if !streaming {
                                ui.horizontal(|ui| {
                                    if icons::button(ui, "copy", 22.0, false, tl!("Copy")).clicked() {
                                        ui.ctx().copy_text(turn.text.clone());
                                    }
                                    if Some(n) == last_answer && icons::button(ui, "rotate-ccw", 22.0, false, tl!("Retry")).clicked() {
                                        acts.push(Act::Retry);
                                    }
                                });
                            }
                        }
                    }
                    ui.add_space(8.0);
                }
                if let Some(run) = &s.running {
                    if run.stopped {
                        ui.label(RichText::new(tl!("(stopped)")).font(theme::regular(12.0)).color(t.text_faint));
                    } else {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(RichText::new(tl!("Answering…")).font(theme::regular(12.5)).color(t.text_muted));
                        });
                    }
                }
                if s.waiting == Some(Waiting::Text) {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new(tl!("Reading the document…")).font(theme::regular(12.5)).color(t.text_muted));
                    });
                }
                if s.waiting == Some(Waiting::Notice) {
                    let provider = super::provider_name(s.choice.provider);
                    let (tokens, pages) = notice_size.unwrap_or((0, 0));
                    egui::Frame::NONE.fill(t.card).stroke(Stroke::new(1.0, t.border)).corner_radius(CornerRadius::same(10)).inner_margin(12).show(
                        ui,
                        |ui| {
                            ui.label(
                                RichText::new(crate::i18n::fmt("Send this document to {provider}?", &[("provider", provider)]))
                                    .font(theme::semibold(13.5))
                                    .color(t.text),
                            );
                            let mut body = crate::i18n::fmt(
                                "About {tokens} tokens (~{pages} pages) goes to {provider} once, for this conversation.",
                                &[("tokens", &tokens.to_string()), ("pages", &pages.to_string()), ("provider", provider)],
                            );
                            if let Some(cli) = super::provider_cli(s.choice.provider) {
                                body.push(' ');
                                body.push_str(&crate::i18n::fmt("{cli} also keeps its own copy in its history.", &[("cli", cli)]));
                            }
                            ui.add(egui::Label::new(RichText::new(body).font(theme::regular(12.5)).color(t.text_muted)).wrap());
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                if crate::widgets::pill_button(ui, tl!("Send"), true).clicked() {
                                    acts.push(Act::NoticeOk);
                                }
                                if crate::widgets::pill_button(ui, tl!("Cancel"), false).clicked() {
                                    acts.push(Act::NoticeCancel);
                                }
                            });
                        },
                    );
                }
                if let Some(e) = &s.error {
                    egui::Frame::NONE.stroke(Stroke::new(1.0, t.danger)).corner_radius(CornerRadius::same(8)).inner_margin(8).show(ui, |ui| {
                        ui.add(egui::Label::new(RichText::new(e).font(theme::regular(12.5)).color(t.danger)).wrap());
                        if ui.link(tl!("Retry")).clicked() {
                            acts.push(Act::Retry);
                        }
                    });
                }
            });
            // Quote chip.
            if let Some((q, page)) = &s.quote {
                egui::Frame::NONE.fill(t.accent_soft).corner_radius(CornerRadius::same(8)).inner_margin(8).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!("“{q}” · p. {}", page.saturating_add(1))).font(theme::regular(12.0)).color(t.text),
                            )
                            .truncate(),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if icons::button(ui, "x", 20.0, false, tl!("Remove quote")).clicked() {
                                acts.push(Act::DropQuote);
                            }
                        });
                    });
                });
                ui.add_space(4.0);
            }
            // Input.
            let id = ui.make_persistent_id("ask-input");
            let focused = ui.memory(|m| m.has_focus(id));
            if focused {
                if s.draft.is_empty()
                    && let Some(sug) = suggestion
                    && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Tab))
                {
                    s.draft = tl!(sug).to_owned();
                    if let Some(mut st) = egui::TextEdit::load_state(ui.ctx(), id) {
                        let end = egui::text::CCursor::new(s.draft.chars().count());
                        st.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
                        st.store(ui.ctx(), id);
                    }
                }
                // Enter alone sends; Shift+Enter is left to the field, which adds a line.
                let send = ui.input_mut(|i| {
                    let before = i.events.len();
                    i.events.retain(|e| !matches!(e, egui::Event::Key { key: Key::Enter, pressed: true, modifiers, .. } if modifiers.is_none()));
                    i.events.len() != before
                });
                if send {
                    acts.push(Act::Send);
                }
            }
            let hint =
                suggestion.map_or_else(|| tl!("Ask a follow-up…").to_owned(), |s| crate::i18n::fmt("{suggestion}  (Tab)", &[("suggestion", tl!(s))]));
            let edit = egui::TextEdit::multiline(&mut s.draft)
                .id(id)
                .hint_text(RichText::new(hint).color(t.text_faint))
                .desired_rows(3)
                .desired_width(f32::INFINITY)
                .font(theme::regular(13.5));
            let r = ui.add(edit);
            if std::mem::take(&mut s.focus_input) {
                r.request_focus();
            }
            ui.horizontal(|ui| {
                let label = picker::button_label(&s.choice);
                let text = ui.add(egui::Button::new(RichText::new(label).font(theme::regular(12.5)).color(t.text_muted)).frame(false));
                let chevron = icons::button(ui, "chevron-down", 20.0, false, tl!("Choose model"));
                let button = text.union(chevron.clone());
                let popup_id = ui.make_persistent_id("ask-picker");
                if text.clicked() || chevron.clicked() {
                    egui::Popup::toggle_id(ui.ctx(), popup_id);
                }
                let choice = s.choice.clone();
                let picker_state = &mut s.picker;
                egui::Popup::new(popup_id, ui.ctx().clone(), egui::PopupAnchor::ParentRect(button.rect), ui.layer_id())
                    .open_memory(None)
                    .kind(egui::PopupKind::Popup)
                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                    .align(egui::RectAlign::TOP_START)
                    .frame(egui::Frame::popup(ui.style()).fill(t.card).corner_radius(CornerRadius::same(10)))
                    .show(|ui| match picker::show(ui, picker_state, &mut prefs, &choice, &t) {
                        Some(picker::PickerAction::Chose(c)) => {
                            acts.push(Act::Choose(c));
                            ui.close();
                        }
                        Some(picker::PickerAction::OpenPreferences) => {
                            acts.push(Act::Preferences);
                            ui.close();
                        }
                        None => {}
                    });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if s.running.as_ref().is_some_and(|r| !r.stopped) {
                        if icons::button(ui, "square", 28.0, false, tl!("Stop")).clicked() {
                            acts.push(Act::Stop);
                        }
                    } else if icons::button(ui, "send", 28.0, false, tl!("Send")).clicked() {
                        acts.push(Act::Send);
                    }
                });
            });
            // Clear, after a confirm.
            if s.confirm_clear {
                let cli = super::provider_cli(s.choice.provider);
                let modal = crate::widgets::show_modal(ui.ctx(), "ask-clear", |ui| {
                    ui.label(RichText::new(tl!("Clear this conversation?")).font(theme::semibold(15.0)).color(t.text));
                    let mut body = crate::i18n::fmt("Deletes the questions and answers saved for \"{name}\".", &[("name", &doc_name)]);
                    if let Some(cli) = cli {
                        body.push(' ');
                        body.push_str(&crate::i18n::fmt("Copies kept by {cli} in its own history aren't touched.", &[("cli", cli)]));
                    }
                    ui.add(egui::Label::new(RichText::new(body).font(theme::regular(13.0)).color(t.text_muted)).wrap());
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if crate::widgets::pill_button(ui, tl!("Clear"), true).clicked() {
                            acts.push(Act::ConfirmClear);
                        }
                        if crate::widgets::pill_button(ui, tl!("Cancel"), false).clicked() {
                            acts.push(Act::CancelClear);
                        }
                    });
                });
                if modal.should_close() {
                    acts.push(Act::CancelClear);
                }
            }
        },
    );
    app.ai = prefs;
    for act in acts {
        apply(app, index, act);
    }
}

fn apply(app: &mut PdfCraftApp, index: usize, act: Act) {
    match act {
        Act::Close => app.choose_right_panel(None),
        Act::Clear => {
            if let Some(s) = app.ask_state_mut(index) {
                s.confirm_clear = true;
            }
        }
        Act::ConfirmClear => {
            if let Some(s) = app.ask_state_mut(index) {
                s.confirm_clear = false;
            }
            app.ask_clear(index);
        }
        Act::CancelClear => {
            if let Some(s) = app.ask_state_mut(index) {
                s.confirm_clear = false;
            }
        }
        Act::Send => app.ask_send_draft(index),
        Act::Ask(q) => app.ask_send(index, &q),
        Act::FillDraft(text) => {
            if let Some(s) = app.ask_state_mut(index) {
                s.draft = tl!(text).to_owned();
                s.focus_input = true;
            }
        }
        Act::NoticeOk => app.ask_notice_ok(index),
        Act::NoticeCancel => app.ask_notice_cancel(index),
        Act::Stop => app.ask_stop(index),
        Act::Retry => app.ask_retry(index),
        Act::Refresh => app.ask_refresh(index),
        Act::GoTo(page) => {
            if let Some(v) = app.views.get_mut(index) {
                v.go_to_page(page);
            }
        }
        Act::Preferences => app.open_ai_preferences(),
        Act::Ocr => app.run_command("ocr.recognize"),
        Act::Choose(c) => app.ask_choose(index, c),
        Act::DropQuote => {
            if let Some(s) = app.ask_state_mut(index) {
                s.quote = None;
            }
        }
    }
}
