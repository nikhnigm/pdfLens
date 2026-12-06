//! The words a reader defined in documents whose underlines are drawn on screen only ("Save
//! underlines in the PDF" off, or a file that can't be changed), remembered by the file's path.
//! With saving on the document's own annotations remember them instead.

use std::path::Path;

use serde_json::{Value, json};

/// How many files' lists are kept (the most recently changed first).
pub const MAX_DOCUMENTS: usize = 100;
/// The most words kept for one file.
const MAX_WORDS: usize = 1000;

/// A defined word and its answer, as the Define cache writes it (`Answer::to_cached`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WordEntry {
    /// Normalised (`pdfcraft_engine::defined_words::normalize`).
    pub phrase: String,
    pub answer: String,
}

/// The on-screen-only word lists of recently used files.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SavedLists {
    /// (path, words), most recent first.
    lists: Vec<(String, Vec<WordEntry>)>,
}

fn key(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

impl SavedLists {
    /// The words remembered for `path`.
    pub fn get(&self, path: &Path) -> &[WordEntry] {
        let k = key(path);
        self.lists.iter().find(|(p, _)| *p == k).map_or(&[], |(_, w)| w.as_slice())
    }

    /// Remember `words` for `path`, as the most recent; an empty list forgets the file.
    pub fn set(&mut self, path: &Path, mut words: Vec<WordEntry>) {
        let k = key(path);
        self.lists.retain(|(p, _)| *p != k);
        if words.is_empty() {
            return;
        }
        words.truncate(MAX_WORDS);
        self.lists.insert(0, (k, words));
        self.lists.truncate(MAX_DOCUMENTS);
    }

    /// The file at `from` is now at `to` (Save As): its words go with it.
    pub fn rename(&mut self, from: &Path, to: &Path) {
        let words = self.get(from).to_vec();
        if !words.is_empty() {
            self.set(from, Vec::new());
            self.set(to, words);
        }
    }

    pub fn to_json(&self) -> Value {
        Value::Array(
            self.lists
                .iter()
                .map(|(path, words)| json!({ "path": path, "words": words.iter().map(|w| json!([w.phrase, w.answer])).collect::<Vec<_>>() }))
                .collect(),
        )
    }

    /// The lists saved in `v`; damaged entries are skipped.
    pub fn from_json(v: &Value) -> Self {
        let mut lists = Vec::new();
        for item in v.as_array().into_iter().flatten().take(MAX_DOCUMENTS) {
            let Some(path) = item["path"].as_str() else { continue };
            let words: Vec<WordEntry> = item["words"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|w| Some(WordEntry { phrase: w.get(0)?.as_str()?.to_owned(), answer: w.get(1)?.as_str()?.to_owned() }))
                .filter(|w| pdfcraft_engine::defined_words::normalize(&w.phrase).as_deref() == Some(w.phrase.as_str()))
                .take(MAX_WORDS)
                .collect();
            if !words.is_empty() && !lists.iter().any(|(p, _): &(String, Vec<WordEntry>)| p == path) {
                lists.push((path.to_owned(), words));
            }
        }
        Self { lists }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(p: &str) -> WordEntry {
        WordEntry { phrase: p.into(), answer: "A French philosopher.".into() }
    }

    #[test]
    fn saved_lists_cap_and_rename() {
        let mut s = SavedLists::default();
        for i in 0..101 {
            s.set(Path::new(&format!("{i}.pdf")), vec![entry("x")]);
        }
        assert!(s.get(Path::new("0.pdf")).is_empty(), "oldest dropped");
        assert_eq!(s.get(Path::new("1.pdf")).len(), 1);
        s.rename(Path::new("100.pdf"), Path::new("new.pdf"));
        assert_eq!(s.get(Path::new("new.pdf")), [entry("x")]);
        assert!(s.get(Path::new("100.pdf")).is_empty());
    }

    #[test]
    fn saved_lists_round_trip_and_skip_damage() {
        let mut s = SavedLists::default();
        s.set(Path::new("a.pdf"), vec![entry("foucault"), entry("care of the")]);
        assert_eq!(SavedLists::from_json(&s.to_json()), s);
        let damaged = json!([{"path": "b.pdf", "words": [["Not Normal", "x"], [1, 2], ["ok", "fine"]]}, {"words": []}, 7]);
        assert_eq!(SavedLists::from_json(&damaged).get(Path::new("b.pdf")), [WordEntry { phrase: "ok".into(), answer: "fine".into() }]);
    }
}
