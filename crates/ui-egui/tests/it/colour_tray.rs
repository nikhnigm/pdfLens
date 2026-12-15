//! The colour tray's set: chosen once, kept across restarts, shown by every swatch grid.

use egui_kittest::kittest::{NodeT, Queryable};
use pdfcraft_ui_egui::PdfCraftApp;
use pdfcraft_ui_egui::comments::{ColourPalette, MAX_COLOURS};

fn rgb(r: u8, g: u8, b: u8) -> [f64; 3] {
    [r, g, b].map(|v| f64::from(v) / 255.0)
}

#[test]
fn colour_tray_survives_a_restart_and_bad_settings() {
    let mut app = PdfCraftApp::new();
    assert_eq!(app.colour_tray, ColourPalette::default());
    // The default set is not written, so a later default reaches people who never changed it.
    assert!(!app.persist().contains("colour_tray"));
    // Nor is the default given in whole 0–255 steps, as the option and Settings' picker give it.
    let hex = ColourPalette::default().to_hex_list();
    app.set_option("colour-tray", &hex).unwrap();
    assert!(!app.persist().contains("colour_tray"), "{hex}");
    app.set_option("colour-tray", "#112233,#445566").unwrap();
    let saved = app.persist();
    let mut restored = PdfCraftApp::new();
    restored.restore(&saved);
    assert_eq!(restored.colour_tray.colours(), &[rgb(0x11, 0x22, 0x33), rgb(0x44, 0x55, 0x66)]);
    // Whatever the settings file holds, the tray has between 1 and 20 colours.
    let huge = format!(r#"{{"colour_tray": [{}]}}"#, ["[0.5, 0.5, 0.5]", "[0.1, 0.2, 0.3]"].repeat(5_000).join(","));
    let many = format!(
        r#"{{"colour_tray": [{}]}}"#,
        (0..10_000).map(|i| format!("[{}, 0.5, 0.5]", f64::from(i % 256) / 255.0)).collect::<Vec<_>>().join(",")
    );
    for bad in [
        "{not json",
        r#"{"colour_tray": []}"#,
        r#"{"colour_tray": "x"}"#,
        r#"{"colour_tray": [["a", 0, 0], [0.1], {"x": 1}, [[1, 2, 3]], [1e308, 0, 0]]}"#,
        &huge,
        &many,
    ] {
        let mut app = PdfCraftApp::new();
        app.restore(bad);
        let n = app.colour_tray.colours().len();
        assert!((1..=MAX_COLOURS).contains(&n), "{n} colours after {:.40}", bad);
    }
}

#[test]
fn colour_tray_option_rejects_junk_unchanged() {
    let mut app = PdfCraftApp::new();
    app.set_option("colour-tray", "#112233").unwrap();
    let before = app.colour_tray.clone();
    for bad in ["red", "", "#12345", "#112233,"] {
        let e = app.set_option("colour-tray", bad).unwrap_err();
        assert!(e.contains("#RRGGBB"), "{bad:?}: {e}");
        assert_eq!(app.colour_tray, before, "{bad:?} changed the set");
    }
    app.set_option("colour-tray", "default").unwrap();
    assert_eq!(app.colour_tray, ColourPalette::default());
}

fn settings() -> egui_kittest::Harness<'static, PdfCraftApp> {
    let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(|_cc| {
        let mut app = PdfCraftApp::new();
        app.set_option("language", "en").unwrap();
        app.set_option("dialog", "preferences").unwrap();
        app
    });
    h.run_steps(4);
    h
}

fn press(h: &mut egui_kittest::Harness<'static, PdfCraftApp>, label: &str) {
    h.get_by_label(label).scroll_to_me();
    h.run_steps(3);
    h.get_by_label(label).click();
    h.run_steps(3);
}

fn disabled(h: &egui_kittest::Harness<'static, PdfCraftApp>, label: &str) -> bool {
    h.get_by_label(label).accesskit_node().is_disabled()
}

#[test]
fn the_settings_card_adds_moves_removes_and_resets() {
    let mut h = settings();
    let white = [1.0, 1.0, 1.0];
    press(&mut h, "Add colour");
    assert_eq!(h.state().colour_tray.colours().len(), 11);
    assert_eq!(h.state().colour_tray.colours().last(), Some(&white), "a colour not in the set is added and selected");
    press(&mut h, "Move left");
    assert_eq!(h.state().colour_tray.colours().get(9), Some(&white));
    press(&mut h, "Remove colour");
    assert_eq!(h.state().colour_tray, ColourPalette::default(), "the selected (added) colour is removed");
    h.state_mut().set_option("colour-tray", "#112233").unwrap();
    h.run_steps(3);
    press(&mut h, "Colour tray: #112233");
    assert!(disabled(&h, "Remove colour"), "the last colour stays");
    press(&mut h, "Reset tray to defaults");
    assert_eq!(h.state().colour_tray, ColourPalette::default());
    let twenty = (0..20).map(|i| format!("#{:02X}0000", i * 10)).collect::<Vec<_>>().join(",");
    h.state_mut().set_option("colour-tray", &twenty).unwrap();
    h.run_steps(3);
    assert!(disabled(&h, "Add colour"), "20 is the most");
}

#[test]
fn a_colour_saved_from_the_tray_joins_the_set() {
    let mut h = settings();
    let c = rgb(0x12, 0x34, 0x56);
    ColourPalette::request_save(&h.ctx, c);
    ColourPalette::request_save(&h.ctx, SWATCHES_YELLOW);
    h.run_steps(2);
    assert_eq!(h.state().colour_tray.colours().len(), 11, "the new colour joins, the existing one is not repeated");
    assert_eq!(h.state().colour_tray.colours().last(), Some(&c));
    assert!(h.state().persist().contains("colour_tray"));
}

const SWATCHES_YELLOW: [f64; 3] = [1.0, 0.94, 0.0];
