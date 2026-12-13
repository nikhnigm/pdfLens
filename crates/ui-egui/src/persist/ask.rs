//! Saved Ask conversations, one per document, in `ask-conversations.json` beside the AI cache.
//! A document's conversation is found by its permanent `/ID` first, then by its path, so a moved
//! file keeps its conversation. Kept until the user clears it.

use std::path::Path;

use pdfcraft_ai::ask::{Role, Turn};
use serde_json::{Value, json};

/// The file in the AI cache folder.
pub const FILE: &str = "ask-conversations.json";
/// How many documents' conversations are kept (the most recently used first).
pub const MAX_DOCUMENTS: usize = 200;
/// The most turns kept for one document (the newest).
const MAX_TURNS: usize = 500;
/// The longest text kept for one turn, in bytes.
const MAX_TURN_BYTES: usize = 64 * 1024;
/// The most all conversations may take together, in bytes of text; the oldest go first.
const MAX_TOTAL_BYTES: usize = 16 * 1024 * 1024;
/// The largest file read back.
const MAX_FILE_BYTES: u64 = 32 * 1024 * 1024;

/// One document's conversation and how to carry it on.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StoredConversation {
    /// The document's `/ID`, as hex.
    pub key: Option<String>,
    pub path: String,
    /// `claude`, `codex` or `custom`.
    pub provider: String,
    pub model: String,
    pub effort: Option<String>,
    /// The provider's session or thread, to resume.
    pub session: Option<String>,
    /// The fingerprint of the text that was sent.
    pub fingerprint: u64,
    /// 0-based pages that were sent.
    pub pages_read: Vec<usize>,
    pub turns: Vec<Turn>,
}

impl StoredConversation {
    fn size(&self) -> usize {
        self.turns.iter().map(|t| t.text.len().saturating_add(t.quote.as_ref().map_or(0, String::len))).fold(0, usize::saturating_add)
    }

    fn capped(mut self) -> Self {
        let excess = self.turns.len().saturating_sub(MAX_TURNS);
        self.turns.drain(..excess);
        for t in &mut self.turns {
            cut(&mut t.text, MAX_TURN_BYTES);
            if let Some(q) = &mut t.quote {
                cut(q, MAX_TURN_BYTES);
            }
        }
        self
    }
}

/// `s` cut to at most `max` bytes, at a character boundary.
fn cut(s: &mut String, max: usize) {
    if s.len() > max {
        let mut end = max;
        while !s.is_char_boundary(end) {
            end = end.saturating_sub(1);
        }
        s.truncate(end);
    }
}

/// All saved conversations, the most recently used first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AskStore {
    items: Vec<StoredConversation>,
}

fn matches(c: &StoredConversation, key: Option<&str>, path: &str) -> bool {
    match (key, c.key.as_deref()) {
        (Some(k), Some(ck)) if k == ck => true,
        _ => c.path == path,
    }
}

impl AskStore {
    /// The conversation of the document with `key` (its `/ID`) at `path`: by key first, then by
    /// path.
    pub fn find(&self, key: Option<&str>, path: &Path) -> Option<&StoredConversation> {
        let path = path.to_string_lossy();
        key.and_then(|k| self.items.iter().find(|c| c.key.as_deref() == Some(k))).or_else(|| self.items.iter().find(|c| c.path == path))
    }

    /// Saves `c` as the most recent, replacing the document's earlier one.
    pub fn put(&mut self, c: StoredConversation) {
        let c = c.capped();
        let key = c.key.clone();
        self.items.retain(|old| !matches(old, key.as_deref(), &c.path));
        self.items.insert(0, c);
        self.items.truncate(MAX_DOCUMENTS);
        let mut total = 0usize;
        self.items.retain(|c| {
            total = total.saturating_add(c.size());
            total <= MAX_TOTAL_BYTES
        });
    }

    /// Forgets the conversation of the document with `key` at `path`.
    pub fn remove(&mut self, key: Option<&str>, path: &Path) {
        let path = path.to_string_lossy();
        self.items.retain(|c| !matches(c, key, &path));
    }

    /// Forgets every conversation.
    pub fn clear(&mut self) {
        self.items.clear();
    }

    /// How many documents have a conversation.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn to_json(&self) -> Value {
        let items: Vec<Value> = self
            .items
            .iter()
            .map(|c| {
                let turns: Vec<Value> = c
                    .turns
                    .iter()
                    .map(|t| json!({ "role": if t.role == Role::User { "user" } else { "assistant" }, "text": t.text, "quote": t.quote }))
                    .collect();
                json!({
                    "key": c.key, "path": c.path, "provider": c.provider, "model": c.model, "effort": c.effort,
                    "session": c.session, "fingerprint": c.fingerprint.to_string(), "pages_read": c.pages_read, "turns": turns,
                })
            })
            .collect();
        json!({ "version": 1, "conversations": items })
    }

    /// The conversations saved in `v`; damaged entries and turns are skipped.
    pub fn from_json(v: &Value) -> Self {
        let mut store = AskStore::default();
        let s = |v: &Value| v.as_str().map(str::to_owned);
        for item in v["conversations"].as_array().into_iter().flatten().take(MAX_DOCUMENTS) {
            let Some(path) = item["path"].as_str() else { continue };
            let turns: Vec<Turn> = item["turns"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|t| {
                    let role = match t["role"].as_str()? {
                        "user" => Role::User,
                        "assistant" => Role::Assistant,
                        _ => return None,
                    };
                    Some(Turn { role, text: t["text"].as_str()?.to_owned(), quote: s(&t["quote"]) })
                })
                .collect();
            let c = StoredConversation {
                key: s(&item["key"]).filter(|k| !k.is_empty() && k.len() <= 64 && k.bytes().all(|b| b.is_ascii_hexdigit())),
                path: path.to_owned(),
                provider: s(&item["provider"]).unwrap_or_default(),
                model: s(&item["model"]).unwrap_or_default(),
                effort: s(&item["effort"]),
                session: s(&item["session"]).filter(|id| id.len() <= 200),
                fingerprint: item["fingerprint"].as_str().and_then(|f| f.parse().ok()).unwrap_or(0),
                pages_read: item["pages_read"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_u64)
                    .filter_map(|p| usize::try_from(p).ok())
                    .take(100_000)
                    .collect(),
                turns,
            }
            .capped();
            if !store.items.iter().any(|old| matches(old, c.key.as_deref(), &c.path)) {
                store.items.push(c);
            }
        }
        store
    }

    /// The conversations saved in `dir`; none when the file is missing, too large or damaged.
    pub fn load(dir: &Path) -> Self {
        let path = dir.join(FILE);
        match std::fs::metadata(&path) {
            Ok(m) if m.is_file() && m.len() <= MAX_FILE_BYTES => {}
            _ => return Self::default(),
        }
        std::fs::read(&path).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).map(|v| Self::from_json(&v)).unwrap_or_default()
    }

    /// Writes the conversations to `dir`, through a temporary file so a crash leaves the old one.
    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let tmp = dir.join(format!("{FILE}.tmp"));
        std::fs::write(&tmp, self.to_json().to_string())?;
        std::fs::rename(&tmp, dir.join(FILE))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conv(key: Option<&str>, path: &str, text: &str) -> StoredConversation {
        StoredConversation {
            key: key.map(str::to_owned),
            path: path.into(),
            provider: "claude".into(),
            model: "sonnet".into(),
            turns: vec![
                Turn { role: Role::User, text: text.into(), quote: Some("q".into()) },
                Turn { role: Role::Assistant, text: "a".into(), quote: None },
            ],
            ..StoredConversation::default()
        }
    }

    #[test]
    fn find_by_key_then_path() {
        let mut s = AskStore::default();
        s.put(conv(Some("ab"), "C:/a.pdf", "one"));
        s.put(conv(None, "C:/b.pdf", "two"));
        assert_eq!(s.find(Some("ab"), Path::new("C:/elsewhere.pdf")).unwrap().turns[0].text, "one");
        assert_eq!(s.find(None, Path::new("C:/b.pdf")).unwrap().turns[0].text, "two");
        assert_eq!(s.find(Some("cd"), Path::new("C:/b.pdf")).unwrap().turns[0].text, "two", "an unknown key falls back to the path");
        assert!(s.find(Some("cd"), Path::new("C:/c.pdf")).is_none());
    }

    #[test]
    fn moved_file_found_by_key_and_replaced() {
        let mut s = AskStore::default();
        s.put(conv(Some("ab"), "C:/old/a.pdf", "first"));
        s.put(conv(Some("ab"), "C:/new/a.pdf", "second"));
        assert_eq!(s.len(), 1);
        assert_eq!(s.find(Some("ab"), Path::new("C:/x.pdf")).unwrap().path, "C:/new/a.pdf");
    }

    #[test]
    fn caps_apply() {
        let mut s = AskStore::default();
        for i in 0..(MAX_DOCUMENTS + 5) {
            s.put(conv(None, &format!("{i}.pdf"), "x"));
        }
        assert_eq!(s.len(), MAX_DOCUMENTS);
        assert!(s.find(None, Path::new("0.pdf")).is_none(), "oldest dropped");
        let mut long = conv(None, "long.pdf", "short");
        long.turns = (0..MAX_TURNS + 3).map(|_| long.turns[0].clone()).collect();
        long.turns.push(Turn { role: Role::Assistant, text: "é".repeat(MAX_TURN_BYTES), quote: None });
        s.put(long);
        let kept = s.find(None, Path::new("long.pdf")).unwrap();
        assert_eq!(kept.turns.len(), MAX_TURNS, "the newest kept");
        assert!(kept.turns.iter().all(|t| t.text.len() <= MAX_TURN_BYTES));
        // Too much text in all: the oldest documents go.
        for i in 0..300 {
            let mut big = conv(None, &format!("big{i}.pdf"), "x");
            big.turns[0].text = "y".repeat(MAX_TURN_BYTES);
            big.turns = (0..4).map(|_| big.turns[0].clone()).collect();
            s.put(big);
        }
        assert!(s.find(None, Path::new("long.pdf")).is_none(), "the total cap drops the oldest");
        assert!(s.to_json().to_string().len() < 40 * 1024 * 1024);
    }

    #[test]
    fn damaged_json_skips_bad_entries() {
        let v = json!({"conversations": [
            {"path": "a.pdf", "key": "not hex!", "fingerprint": "12", "turns": [{"role": "user", "text": 7}, {"role": "robot", "text": "x"}, {"role": "assistant", "text": "kept"}]},
            {"turns": []},
            7,
            {"path": "a.pdf", "turns": []}
        ]});
        let s = AskStore::from_json(&v);
        assert_eq!(s.len(), 1);
        let c = s.find(None, Path::new("a.pdf")).unwrap();
        assert_eq!(c.key, None);
        assert_eq!(c.fingerprint, 12);
        assert_eq!(c.turns, [Turn { role: Role::Assistant, text: "kept".into(), quote: None }]);
        assert!(AskStore::from_json(&json!("nonsense")).len() == 0);
    }

    #[test]
    fn round_trip_through_disk() {
        let dir = std::env::temp_dir().join(format!("pdfcraft-ask-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = AskStore::default();
        let mut c = conv(Some("ab12"), "C:/a.pdf", "hello");
        c.session = Some("sess".into());
        c.fingerprint = u64::MAX;
        c.pages_read = vec![0, 3];
        c.effort = Some("high".into());
        s.put(c);
        s.save(&dir).unwrap();
        assert_eq!(AskStore::load(&dir), s);
        std::fs::write(dir.join(FILE), b"{broken").unwrap();
        assert!(AskStore::load(&dir).len() == 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn remove_and_clear() {
        let mut s = AskStore::default();
        s.put(conv(Some("ab"), "a.pdf", "x"));
        s.put(conv(None, "b.pdf", "y"));
        s.remove(Some("ab"), Path::new("zzz.pdf"));
        assert_eq!(s.len(), 1);
        s.clear();
        assert_eq!(s.len(), 0);
    }
}
