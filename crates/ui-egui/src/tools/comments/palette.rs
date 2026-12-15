//! The colour tray's set: the colours every swatch grid offers, chosen in Settings.

use pdfcraft_engine::Rgb;

use super::{SWATCHES, color32, menu::same_colour};

/// The most colours the tray holds: four rows of five.
pub const MAX_COLOURS: usize = 20;

/// How many entries of a saved list are read; the rest of a huge or hostile list is ignored.
const MAX_READ: usize = 64;

/// The colours every swatch grid offers, in order: 1 to [`MAX_COLOURS`], each clamped to 0–1 and
/// no two alike. Chosen in Settings ▸ Colour tray and kept across restarts.
#[derive(Clone, Debug, PartialEq)]
pub struct ColourPalette {
    colours: Vec<Rgb>,
}

impl Default for ColourPalette {
    fn default() -> Self {
        Self { colours: SWATCHES.iter().map(|(_, c)| *c).collect() }
    }
}

/// `c` clamped to 0–1, or `None` when a component is not a number.
fn usable(c: Rgb) -> Option<Rgb> {
    c.iter().all(|v| v.is_finite()).then(|| c.map(|v| v.clamp(0.0, 1.0)))
}

impl ColourPalette {
    /// The colours given, without unusable ones or repeats, at most [`MAX_COLOURS`]; none left
    /// gives the default set.
    pub fn new(colours: impl IntoIterator<Item = Rgb>) -> Self {
        let mut p = Self { colours: Vec::new() };
        for c in colours {
            if p.is_full() {
                break;
            }
            p.add(c);
        }
        if p.colours.is_empty() { Self::default() } else { p }
    }

    pub fn colours(&self) -> &[Rgb] {
        &self.colours
    }

    /// The built-in set, also as given in whole 0–255 steps (hex, Settings' picker).
    pub fn is_default(&self) -> bool {
        let default = Self::default();
        self.colours.len() == default.colours.len() && self.colours.iter().zip(&default.colours).all(|(a, b)| same_colour(a, b))
    }

    pub fn is_full(&self) -> bool {
        self.colours.len() >= MAX_COLOURS
    }

    pub fn contains(&self, c: &Rgb) -> bool {
        self.colours.iter().any(|s| same_colour(s, c))
    }

    /// Add `c` at the end; false when full, unusable or already there.
    pub fn add(&mut self, c: Rgb) -> bool {
        match usable(c) {
            Some(c) if !self.is_full() && !self.contains(&c) => {
                self.colours.push(c);
                true
            }
            _ => false,
        }
    }

    /// Add a colour the set doesn't have yet (white, else a grey) and return its place; `None`
    /// when full.
    pub fn add_new(&mut self) -> Option<usize> {
        // 21 candidates 1/21 apart: a set of at most 19 can't be near all of them.
        let candidate = std::iter::once([1.0; 3]).chain((1..=20).map(|k| [f64::from(k) / 21.0; 3])).find(|c| !self.contains(c))?;
        self.add(candidate).then(|| self.colours.len() - 1)
    }

    /// Change the colour at `i`; false when out of range, unusable or like another one.
    pub fn set(&mut self, i: usize, c: Rgb) -> bool {
        let Some(c) = usable(c) else { return false };
        if self.colours.iter().enumerate().any(|(j, s)| j != i && same_colour(s, &c)) {
            return false;
        }
        match self.colours.get_mut(i) {
            Some(slot) => {
                *slot = c;
                true
            }
            None => false,
        }
    }

    /// Remove the colour at `i`; the last colour stays.
    pub fn remove(&mut self, i: usize) -> bool {
        if self.colours.len() <= 1 || i >= self.colours.len() {
            return false;
        }
        self.colours.remove(i);
        true
    }

    pub fn move_left(&mut self, i: usize) -> bool {
        if i == 0 || i >= self.colours.len() {
            return false;
        }
        self.colours.swap(i - 1, i);
        true
    }

    pub fn move_right(&mut self, i: usize) -> bool {
        if i.saturating_add(1) >= self.colours.len() {
            return false;
        }
        self.colours.swap(i, i + 1);
        true
    }

    /// The colour's name for tooltips and screen readers: a built-in colour's own (translated),
    /// any other its `#RRGGBB`.
    pub fn name(c: &Rgb) -> String {
        match SWATCHES.iter().find(|(_, s)| same_colour(s, c)) {
            Some((name, _)) => tl!(name).to_string(),
            None => hex(*c),
        }
    }

    /// `default`, or 1 to [`MAX_COLOURS`] comma-separated `#RRGGBB` colours.
    pub fn parse(s: &str) -> Result<Self, String> {
        let s = s.trim();
        if s.eq_ignore_ascii_case("default") {
            return Ok(Self::default());
        }
        let err = || format!("colour-tray must be \"default\" or 1–{MAX_COLOURS} comma-separated #RRGGBB colours, got {s:?}");
        let colours = s.split(',').map(|part| parse_hex(part.trim()).ok_or_else(err)).collect::<Result<Vec<_>, _>>()?;
        if colours.is_empty() || colours.len() > MAX_COLOURS {
            return Err(err());
        }
        Ok(Self::new(colours))
    }

    pub fn to_hex_list(&self) -> String {
        self.colours.iter().map(|c| hex(*c)).collect::<Vec<_>>().join(",")
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!(self.colours)
    }

    /// The set saved by [`to_json`](Self::to_json); anything unusable in it is skipped, and
    /// nothing usable gives the default set.
    pub fn from_json(v: &serde_json::Value) -> Self {
        let Some(items) = v.as_array() else { return Self::default() };
        Self::new(items.iter().take(MAX_READ).filter_map(triple))
    }

    fn id() -> egui::Id {
        egui::Id::unique("pdfcraft-colour-tray")
    }

    fn saved_id() -> egui::Id {
        egui::Id::unique("pdfcraft-colour-tray-saved")
    }

    /// Make this the set the swatch grids show (the app does this each frame).
    pub fn publish(&self, ctx: &egui::Context) {
        ctx.data_mut(|d| d.insert_temp(Self::id(), self.clone()));
    }

    /// The set the swatch grids show: the published one, else the default.
    pub fn published(ctx: &egui::Context) -> Self {
        ctx.data(|d| d.get_temp::<Self>(Self::id())).unwrap_or_default()
    }

    /// Ask the app to add `c` to its set ("Save to tray"); the app takes it next frame.
    pub fn request_save(ctx: &egui::Context, c: Rgb) {
        ctx.data_mut(|d| d.get_temp_mut_or_default::<Vec<Rgb>>(Self::saved_id()).push(c));
        ctx.request_repaint();
    }

    /// The colours asked to be saved since the last call.
    pub fn take_saved(ctx: &egui::Context) -> Vec<Rgb> {
        ctx.data_mut(|d| d.remove_temp::<Vec<Rgb>>(Self::saved_id())).unwrap_or_default()
    }
}

fn hex(c: Rgb) -> String {
    let [r, g, b, _] = color32(c).to_array();
    format!("#{r:02X}{g:02X}{b:02X}")
}

fn parse_hex(s: &str) -> Option<Rgb> {
    let digits = s.strip_prefix('#')?;
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |i: usize| digits.get(i..i + 2).and_then(|h| u8::from_str_radix(h, 16).ok());
    Some([byte(0)?, byte(2)?, byte(4)?].map(|v| f64::from(v) / 255.0))
}

fn triple(v: &serde_json::Value) -> Option<Rgb> {
    let a = v.as_array()?;
    match a.as_slice() {
        [r, g, b] => Some([r.as_f64()?, g.as_f64()?, b.as_f64()?]),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rgb(r: u8, g: u8, b: u8) -> Rgb {
        [r, g, b].map(|v| f64::from(v) / 255.0)
    }

    #[test]
    fn new_sanitises_dedupes_caps_and_never_empties() {
        let p = ColourPalette::new([[f64::NAN, 0.0, 0.0], [1.7, -0.5, 0.25], [0.2, 0.3, 0.4], [0.205, 0.3, 0.4]]);
        assert_eq!(p.colours(), &[[1.0, 0.0, 0.25], [0.2, 0.3, 0.4]]);
        let many = ColourPalette::new((0..30u8).map(|i| rgb(i * 8, 0, 0)));
        assert_eq!(many.colours().len(), MAX_COLOURS);
        assert_eq!(ColourPalette::new([]), ColourPalette::default());
        assert_eq!(ColourPalette::new([[f64::INFINITY, 0.0, 0.0]]), ColourPalette::default());
        assert_eq!(ColourPalette::default().colours().len(), SWATCHES.len());
        assert!(ColourPalette::default().is_default());
    }

    #[test]
    fn edits_respect_bounds() {
        let mut one = ColourPalette::new([rgb(1, 2, 3)]);
        assert!(!one.remove(0), "the last colour stays");
        assert!(!one.move_left(0));
        assert!(!one.move_right(0));
        assert!(one.add(rgb(200, 0, 0)));
        assert!(!one.add(rgb(200, 0, 0)), "no duplicates");
        assert!(!one.add([f64::NAN, 0.0, 0.0]));
        assert!(!one.set(1, rgb(1, 2, 3)), "would duplicate the first");
        assert!(!one.set(5, rgb(9, 9, 9)), "out of range");
        assert!(one.set(1, rgb(0, 200, 0)));
        assert!(one.move_left(1));
        assert_eq!(one.colours(), &[rgb(0, 200, 0), rgb(1, 2, 3)]);
        assert!(!one.move_right(1), "already last");
        assert!(one.remove(0));
        assert!(!one.remove(3));
        let mut full = ColourPalette::new((0..20u8).map(|i| rgb(i * 10, 0, 0)));
        assert!(full.is_full());
        assert!(!full.add(rgb(0, 0, 255)));
        assert!(full.contains(&rgb(10, 0, 0)));
    }

    #[test]
    fn parse_accepts_hex_and_default_and_rejects_junk() {
        let p = ColourPalette::parse(" #FFF000, #00aaff ").unwrap();
        assert_eq!(p.colours(), &[rgb(255, 240, 0), rgb(0, 170, 255)]);
        assert_eq!(p.to_hex_list(), "#FFF000,#00AAFF");
        assert_eq!(ColourPalette::parse("default").unwrap(), ColourPalette::default());
        let too_many = (0..21).map(|i| format!("#{i:02X}0000")).collect::<Vec<_>>().join(",");
        for bad in ["", "red", "#FFF", "#GGGGGG", "#FFF000,", "#ÿÿÿÿÿÿ", too_many.as_str()] {
            let e = ColourPalette::parse(bad).unwrap_err();
            assert!(e.contains("default") && e.contains("#RRGGBB"), "{bad:?}: {e}");
        }
    }

    #[test]
    fn json_round_trips_and_survives_junk() {
        let p = ColourPalette::new([rgb(1, 2, 3), rgb(4, 5, 6)]);
        assert_eq!(ColourPalette::from_json(&p.to_json()), p);
        for junk in [serde_json::json!({}), serde_json::json!("x"), serde_json::json!([[1, 2]]), serde_json::json!([]), serde_json::Value::Null] {
            assert_eq!(ColourPalette::from_json(&junk), ColourPalette::default(), "{junk}");
        }
        let huge = serde_json::Value::Array((0..10_000).map(|i| serde_json::json!([f64::from(i % 256) / 255.0, 0.5, 0.5])).collect());
        let p = ColourPalette::from_json(&huge);
        assert!(!p.colours().is_empty() && p.colours().len() <= MAX_COLOURS);
    }

    #[test]
    fn a_rounded_copy_of_the_defaults_is_the_default() {
        // As given in hex, or edited back in Settings' picker (whole 0–255 steps).
        let hex = ColourPalette::parse(&ColourPalette::default().to_hex_list()).unwrap();
        assert!(hex.is_default(), "{}", hex.to_hex_list());
        assert!(!ColourPalette::new(ColourPalette::default().colours().iter().take(9).copied()).is_default());
    }

    #[test]
    fn names_are_built_in_names_or_hex() {
        assert_eq!(ColourPalette::name(&SWATCHES[0].1), "Yellow");
        assert_eq!(ColourPalette::name(&rgb(18, 52, 86)), "#123456");
    }

    #[test]
    fn the_set_travels_through_the_context() {
        let ctx = egui::Context::default();
        assert_eq!(ColourPalette::published(&ctx), ColourPalette::default());
        let p = ColourPalette::new([rgb(1, 2, 3)]);
        p.publish(&ctx);
        assert_eq!(ColourPalette::published(&ctx), p);
        assert!(ColourPalette::take_saved(&ctx).is_empty());
        ColourPalette::request_save(&ctx, rgb(9, 9, 9));
        assert_eq!(ColourPalette::take_saved(&ctx), vec![rgb(9, 9, 9)]);
        assert!(ColourPalette::take_saved(&ctx).is_empty(), "taken once");
    }
}
