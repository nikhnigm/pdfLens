//! `pronounce` and `pronounce_voices` against a stand-in speech backend, so no sound is played,
//! and `ai_define`'s respelling against a stand-in provider.

use pdfcraft_automation::{Automation, Content, ToolError, tools};
use pdfcraft_platform::speech::{Backend, Options, Player, Voice};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

/// What the stand-in was asked to say, with the voice it was asked for.
type Said = Arc<Mutex<Vec<(String, Option<String>)>>>;

struct Fake {
    said: Said,
    fail: Option<&'static str>,
}

fn voice(id: &str, language: &str) -> Voice {
    Voice { id: id.into(), name: id.into(), language: language.into() }
}

impl Backend for Fake {
    fn voices(&mut self) -> Result<Vec<Voice>, String> {
        Ok(vec![voice("zira", "en-US"), voice("hazel", "en-GB"), voice("kalpana", "hi-IN")])
    }
    fn start(&mut self, text: &str, options: &Options) -> Result<(), String> {
        if let Some(why) = self.fail {
            return Err(why.into());
        }
        self.said.lock().unwrap().push((text.into(), options.voice.clone()));
        Ok(())
    }
    fn pause(&mut self) -> Result<(), String> {
        Ok(())
    }
    fn resume(&mut self) -> Result<(), String> {
        Ok(())
    }
    fn stop(&mut self) -> Result<(), String> {
        Ok(())
    }
    fn finished(&mut self) -> Result<bool, String> {
        Ok(true)
    }
}

fn speaking(fail: Option<&'static str>) -> (Automation, Said) {
    let said = Said::default();
    let a = Automation::new().with_speech_player(Player::with_backend(Box::new(Fake { said: said.clone(), fail })));
    (a, said)
}

fn call(a: &mut Automation, tool: &str, args: Value) -> Result<Value, ToolError> {
    a.call(tool, &args).map(|mut c| match c.remove(0) {
        Content::Json(v) => v,
        other => panic!("{tool}: expected JSON, got {other:?}"),
    })
}

#[test]
fn pronounce_says_the_text_once() {
    let (mut a, said) = speaking(None);
    let reply = call(&mut a, "pronounce", json!({ "text": "Foucault" })).unwrap();
    assert_eq!(reply, json!({ "spoken": true, "voice": null }));
    assert_eq!(*said.lock().unwrap(), [("Foucault".to_owned(), None)]);
}

#[test]
fn pronounce_passes_the_chosen_voice() {
    let (mut a, said) = speaking(None);
    let reply = call(&mut a, "pronounce", json!({ "text": "tomato", "voice": "hazel" })).unwrap();
    assert_eq!(reply["voice"], "hazel");
    assert_eq!(said.lock().unwrap()[0], ("tomato".to_owned(), Some("hazel".to_owned())));
}

#[test]
fn pronounce_rejects_empty_long_and_multiline_text() {
    let (mut a, said) = speaking(None);
    for text in ["", "   ", "two\nlines", &"a".repeat(201)] {
        let e = call(&mut a, "pronounce", json!({ "text": text })).unwrap_err();
        assert!(e.to_string().contains("1–200 characters on one line"), "{e}");
    }
    assert!(said.lock().unwrap().is_empty());
}

#[test]
fn pronounce_reports_a_backend_error() {
    let (mut a, _) = speaking(Some("no audio device"));
    let e = call(&mut a, "pronounce", json!({ "text": "Foucault" })).unwrap_err();
    assert!(e.to_string().contains("no audio device"), "{e}");
}

#[test]
fn pronounce_voices_lists_language_tags() {
    let (mut a, _) = speaking(None);
    let reply = call(&mut a, "pronounce_voices", json!({})).unwrap();
    assert_eq!(reply["supported"], true);
    let tags: Vec<&str> = reply["voices"].as_array().unwrap().iter().map(|v| v["language"].as_str().unwrap()).collect();
    assert_eq!(tags, ["en-US", "en-GB", "hi-IN"]);
    assert_eq!(reply["voices"][1], json!({ "id": "hazel", "name": "hazel", "language": "en-GB" }));
}

#[test]
fn pronounce_tools_are_advertised() {
    let all = tools();
    let pronounce = all.iter().find(|t| t.name == "pronounce").unwrap();
    assert!(!pronounce.read_only, "it plays sound on the host");
    let voices = all.iter().find(|t| t.name == "pronounce_voices").unwrap();
    assert!(voices.read_only);
}

#[test]
fn ai_define_returns_the_respelling() {
    let dir = tempfile::tempdir().unwrap();
    let answer = dir.path().join("answer.txt");
    std::fs::write(&answer, "Say: *fu*\u{b7}koh\nA French philosopher.\n").unwrap();
    let command = if cfg!(windows) { format!("cmd /C type \"{}\"", answer.display()) } else { format!("cat \"{}\"", answer.display()) };
    let mut a = Automation::new();
    let reply =
        call(&mut a, "ai_define", json!({ "word": "Foucault", "sentence": "Foucault wrote it.", "provider": "custom", "command": command })).unwrap();
    assert_eq!(reply["meaning"], "A French philosopher.");
    assert_eq!(reply["respelling"], json!({ "text": "fu\u{b7}koh", "syllables": ["fu", "koh"], "stressed": 0 }));
}

#[test]
fn ai_define_without_a_respelling_says_null() {
    let mut a = Automation::new();
    let command = if cfg!(windows) { "cmd /C echo Brief." } else { "sh -c \"echo Brief.\"" };
    let reply = call(&mut a, "ai_define", json!({ "word": "ephemeral", "sentence": "x", "provider": "custom", "command": command })).unwrap();
    assert_eq!(reply["respelling"], Value::Null);
}
