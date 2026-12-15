//! Ask's model picker: providers on a rail, their models with a search field and favourite stars,
//! and the reasoning levels of the model chosen.

use egui::{AtomExt as _, Color32, CornerRadius, RichText, Sense, Stroke, vec2};
use pdfcraft_ai::{ModelChoice, ProviderKind};

use super::AskChoice;
use crate::ai_define::{AiPrefs, MAX_FAVOURITES};
use crate::theme::{self, Tokens};

/// Models shown before "Show more".
const FIRST_MODELS: usize = 6;
/// The popup's width.
pub(crate) const WIDTH: f32 = 560.0;

/// Which column of the rail is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Current,
    Favourites,
    Provider(ProviderKind),
}

/// What the popup remembers while open.
#[derive(Default)]
pub struct PickerState {
    pub tab: Tab,
    pub search: String,
    pub more: bool,
    /// Models read for each provider (Codex reads a file, so once).
    models: Vec<(ProviderKind, Vec<ModelChoice>)>,
}

/// What the user did in the picker.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum PickerAction {
    Chose(AskChoice),
    OpenPreferences,
}

impl PickerState {
    fn models(&mut self, kind: ProviderKind) -> &[ModelChoice] {
        if !self.models.iter().any(|(k, _)| *k == kind) {
            let list = match kind {
                ProviderKind::Claude => pdfcraft_ai::claude_models(),
                #[cfg(not(target_arch = "wasm32"))]
                ProviderKind::Codex => {
                    let mut l = vec![ModelChoice::new("", tl!("Codex default"), tl!("The model in Codex's own settings"))];
                    l.extend(pdfcraft_ai::codex_models());
                    l
                }
                _ => Vec::new(),
            };
            self.models.push((kind, list));
        }
        self.models.iter().find(|(k, _)| *k == kind).map_or(&[], |(_, l)| l.as_slice())
    }
}

/// The key a favourite is stored under.
fn fav_key(kind: ProviderKind, model: &str) -> String {
    format!("{}:{model}", kind.id())
}

/// The letter tile standing for a provider (no brand logos).
fn tile(ui: &mut egui::Ui, letter: &str, on: bool, t: &Tokens) {
    let (rect, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
    let fill = if on { t.accent } else { t.field };
    let ink = if on { Color32::WHITE } else { t.text };
    ui.painter().rect_filled(rect, CornerRadius::same(6), fill);
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, letter, theme::semibold(12.0), ink);
}

fn rail_item(ui: &mut egui::Ui, label: &str, letter: Option<&str>, icon: Option<&str>, on: bool, t: &Tokens) -> egui::Response {
    let r = ui
        .horizontal(|ui| {
            ui.set_min_width(120.0);
            match (letter, icon) {
                (Some(l), _) => tile(ui, l, on, t),
                (None, Some(i)) => {
                    let _ = crate::widgets::icons::button(ui, i, 22.0, on, label);
                }
                _ => {}
            }
            ui.label(RichText::new(label).font(if on { theme::semibold(13.0) } else { theme::regular(13.0) }).color(t.text));
        })
        .response;
    let r = ui.interact(r.rect, ui.next_auto_id(), Sense::click());
    if r.hovered() {
        ui.painter().rect_stroke(r.rect.expand(2.0), CornerRadius::same(6), Stroke::new(1.0, t.border), egui::StrokeKind::Outside);
    }
    r.on_hover_text(label)
}

/// The label of `choice` in the model button: "Provider · Model · Effort".
pub(crate) fn button_label(choice: &AskChoice) -> String {
    let mut parts = vec![super::provider_name(choice.provider).to_owned()];
    if choice.provider != ProviderKind::Custom {
        parts.push(if choice.model.is_empty() { tl!("Default").to_owned() } else { choice.model.clone() });
    }
    if let Some(e) = &choice.effort {
        parts.push(effort_label(e));
    }
    parts.join(" · ")
}

fn effort_label(e: &str) -> String {
    let mut c = e.chars();
    match c.next() {
        Some(f) if e == "xhigh" => format!("{}-{}", f.to_uppercase(), c.as_str()).replace("X-high", "Extra high"),
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// Draws the picker's contents.
pub(crate) fn show(ui: &mut egui::Ui, state: &mut PickerState, prefs: &mut AiPrefs, choice: &AskChoice, t: &Tokens) -> Option<PickerAction> {
    let mut action = None;
    if state.tab == Tab::Current {
        state.tab = Tab::Provider(choice.provider);
    }
    ui.set_width(WIDTH);
    // Where the column dividers go; drawn once the row's height is known.
    let mut dividers: Vec<f32> = Vec::new();
    let row = ui.horizontal_top(|ui| {
        // Rail.
        ui.vertical(|ui| {
            ui.set_width(130.0);
            ui.spacing_mut().item_spacing.y = 6.0;
            if rail_item(ui, tl!("Favourites"), None, Some("star"), state.tab == Tab::Favourites, t).clicked() {
                state.tab = Tab::Favourites;
            }
            for (kind, letter) in [(ProviderKind::Claude, "C"), (ProviderKind::Codex, "X")] {
                if rail_item(ui, super::provider_name(kind), Some(letter), None, state.tab == Tab::Provider(kind), t).clicked() {
                    state.tab = Tab::Provider(kind);
                    state.more = false;
                }
            }
            if rail_item(ui, tl!("Custom"), None, Some("square-terminal"), state.tab == Tab::Provider(ProviderKind::Custom), t).clicked() {
                state.tab = Tab::Provider(ProviderKind::Custom);
            }
        });
        dividers.push(divider(ui));
        // Models.
        ui.vertical(|ui| {
            ui.set_width(250.0);
            let rows: Vec<(ProviderKind, ModelChoice)> = match state.tab {
                Tab::Favourites => {
                    let favs = prefs.ask_favourites.clone();
                    favs.iter()
                        .filter_map(|f| {
                            let (p, m) = f.split_once(':')?;
                            let kind = ProviderKind::from_id(p)?;
                            let model = state.models(kind).iter().find(|c| c.id == m).cloned().unwrap_or_else(|| ModelChoice::new(m, m, ""));
                            Some((kind, model))
                        })
                        .collect()
                }
                Tab::Provider(ProviderKind::Custom) | Tab::Current => Vec::new(),
                Tab::Provider(kind) => state.models(kind).iter().cloned().map(|m| (kind, m)).collect(),
            };
            if state.tab == Tab::Provider(ProviderKind::Custom) {
                let command = prefs.provider.custom.trim();
                let label = if command.is_empty() { tl!("No command set").to_owned() } else { short(command, 40) };
                let on = choice.provider == ProviderKind::Custom;
                let r = ui.add(egui::Button::selectable(on, RichText::new(label).font(egui::FontId::monospace(12.0))).min_size(vec2(240.0, 26.0)));
                if r.clicked() && !command.is_empty() {
                    action = Some(PickerAction::Chose(AskChoice { provider: ProviderKind::Custom, model: String::new(), effort: None }));
                }
            } else {
                let search = ui.add(egui::TextEdit::singleline(&mut state.search).hint_text(tl!("Search models")).desired_width(240.0));
                let _ = search;
                let q = state.search.to_lowercase();
                let filtered: Vec<&(ProviderKind, ModelChoice)> =
                    rows.iter().filter(|(_, m)| q.is_empty() || m.label.to_lowercase().contains(&q) || m.id.to_lowercase().contains(&q)).collect();
                let shown = if state.more || !q.is_empty() { filtered.len() } else { filtered.len().min(FIRST_MODELS) };
                if filtered.is_empty() {
                    ui.label(RichText::new(tl!("No models")).font(theme::regular(12.5)).color(t.text_muted));
                }
                for (kind, m) in filtered.iter().take(shown) {
                    ui.horizontal(|ui| {
                        let key = fav_key(*kind, &m.id);
                        let starred = prefs.ask_favourites.contains(&key);
                        let tip = if starred { tl!("Remove from favourites") } else { tl!("Add to favourites") };
                        if crate::widgets::icons::button(ui, "star", 22.0, starred, tip).clicked() {
                            if starred {
                                prefs.ask_favourites.retain(|f| f != &key);
                            } else if prefs.ask_favourites.len() < MAX_FAVOURITES {
                                prefs.ask_favourites.push(key);
                            }
                        }
                        let on = choice.provider == *kind && choice.model == m.id;
                        let text = if m.note.is_empty() { m.label.clone() } else { format!("{}  ·  {}", m.label, m.note) };
                        // The text fills the row and starts at its left, so names of every length line up.
                        let text = egui::Atom::from(RichText::new(text).font(theme::regular(13.0)))
                            .atom_grow(true)
                            .atom_shrink(true)
                            .atom_align(egui::Align2::LEFT_CENTER);
                        let r = ui.add(egui::Button::selectable(on, text).min_size(vec2(210.0, 24.0)).truncate());
                        if r.clicked() {
                            let effort = if choice.provider == *kind && m.efforts.contains(&choice.effort.clone().unwrap_or_default()) {
                                choice.effort.clone()
                            } else {
                                None
                            };
                            action = Some(PickerAction::Chose(AskChoice { provider: *kind, model: m.id.clone(), effort }));
                        }
                    });
                }
                if filtered.len() > shown && ui.link(tl!("Show more")).clicked() {
                    state.more = true;
                }
            }
        });
        // Reasoning, for the chosen model when it has levels.
        let efforts: Vec<String> = match choice.provider {
            ProviderKind::Custom => Vec::new(),
            kind => state.models(kind).iter().find(|m| m.id == choice.model).map(|m| m.efforts.clone()).unwrap_or_default(),
        };
        if !efforts.is_empty() {
            let default = match choice.provider {
                ProviderKind::Custom => None,
                kind => state.models(kind).iter().find(|m| m.id == choice.model).and_then(|m| m.default_effort.clone()),
            };
            dividers.push(divider(ui));
            ui.vertical(|ui| {
                ui.label(RichText::new(tl!("Reasoning")).font(theme::semibold(12.0)).color(t.text_muted));
                for e in &efforts {
                    let on = choice.effort.as_deref() == Some(e.as_str()) || (choice.effort.is_none() && default.as_deref() == Some(e.as_str()));
                    let mut text = effort_label(e);
                    if default.as_deref() == Some(e.as_str()) {
                        text = format!("{text}  {}", tl!("Default"));
                    }
                    if ui.add(egui::Button::selectable(on, RichText::new(text).font(theme::regular(13.0))).min_size(vec2(110.0, 24.0))).clicked() {
                        action =
                            Some(PickerAction::Chose(AskChoice { provider: choice.provider, model: choice.model.clone(), effort: Some(e.clone()) }));
                    }
                }
            });
        }
    });
    let stroke = ui.visuals().widgets.noninteractive.bg_stroke;
    for x in dividers {
        ui.painter().vline(x, row.response.rect.y_range(), stroke);
    }
    ui.separator();
    ui.horizontal(|ui| {
        let foot = match state.tab {
            Tab::Provider(ProviderKind::Codex) => tl!("Models come from Codex's model list on this machine."),
            Tab::Provider(ProviderKind::Custom) => tl!("Runs the command set in Preferences > AI."),
            _ => tl!("Models come from your installed Claude CLI."),
        };
        ui.label(RichText::new(foot).font(theme::regular(12.0)).color(t.text_muted));
        if ui.link(tl!("Preferences > AI")).clicked() {
            action = Some(PickerAction::OpenPreferences);
        }
    });
    action
}

/// Room for a column divider, returning where its line goes. `ui.separator()` would take the
/// height left in the popup, which is the popup's height from the frame before, so the popup would
/// grow every frame.
fn divider(ui: &mut egui::Ui) -> f32 {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.spacing().item_spacing.x, 0.0), Sense::hover());
    rect.center().x
}

/// `s` cut to `max` characters with an ellipsis.
fn short(s: &str, max: usize) -> String {
    if s.chars().count() <= max { s.to_owned() } else { s.chars().take(max.saturating_sub(1)).collect::<String>() + "…" }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn button_label_names_provider_model_effort() {
        let c = AskChoice { provider: ProviderKind::Claude, model: "sonnet".into(), effort: Some("high".into()) };
        assert_eq!(button_label(&c), "Claude · sonnet · High");
        let c = AskChoice { provider: ProviderKind::Custom, model: String::new(), effort: None };
        assert_eq!(button_label(&c), "Custom");
        assert_eq!(effort_label("xhigh"), "Extra high");
    }
}
