//! Claude Code's stream-json mode: `claude -p --input-format stream-json --output-format
//! stream-json`. Each user message is one JSON line on stdin; the CLI answers with JSON lines
//! (`system`/`init`, `stream_event` deltas, `assistant`, `result`) and keeps the session open.

use super::{Event, short};
use serde_json::{Value, json};

/// The arguments for a session: stream-json both ways, partial messages for streaming, and the
/// same lockdown as Define (no tools, no MCP servers, no slash commands). `--safe-mode` leaves
/// out the user's own Claude Code setup (CLAUDE.md, hooks, plugins, output style): it would
/// change how answers read, and its hooks made a session start about three times slower.
pub fn args(model: &str, effort: Option<&str>, resume: Option<&str>) -> Vec<String> {
    let mut a: Vec<String> = [
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        "--tools",
        "",
        "--strict-mcp-config",
        "--disable-slash-commands",
        "--safe-mode",
    ]
    .map(String::from)
    .into();
    let mut add = |flag: &str, value: &str| {
        if !value.trim().is_empty() {
            a.push(flag.to_owned());
            a.push(value.trim().to_owned());
        }
    };
    add("--model", model);
    add("--effort", effort.unwrap_or_default());
    add("--resume", resume.unwrap_or_default());
    a
}

/// A user message, as one line.
pub fn user_line(text: &str) -> String {
    json!({"type": "user", "message": {"role": "user", "content": [{"type": "text", "text": text}]}}).to_string()
}

/// Asks the running session to switch model.
pub fn set_model_line(request_id: &str, model: &str) -> String {
    json!({"type": "control_request", "request_id": request_id, "request": {"subtype": "set_model", "model": model}}).to_string()
}

/// Asks the running session to stop the answer it is giving.
pub fn interrupt_line(request_id: &str) -> String {
    json!({"type": "control_request", "request_id": request_id, "request": {"subtype": "interrupt"}}).to_string()
}

/// Reads the CLI's output lines into [`Event`]s.
#[derive(Debug, Default)]
pub struct ClaudeDecoder {
    /// The answer so far.
    text: String,
    /// Whether this answer came as deltas (then whole `assistant` messages are not added again).
    streamed: bool,
}

impl ClaudeDecoder {
    /// The events in one output line; none for a line that isn't one of the CLI's messages.
    pub fn line(&mut self, line: &str) -> Vec<Event> {
        let Ok(v) = serde_json::from_str::<Value>(line.trim()) else { return Vec::new() };
        let kind = v.get("type").and_then(Value::as_str).unwrap_or_default();
        match kind {
            "system" if v.get("subtype").and_then(Value::as_str) == Some("init") => {
                v.get("session_id").and_then(Value::as_str).map(|s| vec![Event::Started { session: s.to_owned() }]).unwrap_or_default()
            }
            "stream_event" => {
                let event = v.get("event");
                let delta = event.filter(|e| e.get("type").and_then(Value::as_str) == Some("content_block_delta")).and_then(|e| e.get("delta"));
                match delta
                    .filter(|d| d.get("type").and_then(Value::as_str) == Some("text_delta"))
                    .and_then(|d| d.get("text"))
                    .and_then(Value::as_str)
                {
                    Some(t) if !t.is_empty() => {
                        self.streamed = true;
                        self.text.push_str(t);
                        vec![Event::Delta(t.to_owned())]
                    }
                    _ => Vec::new(),
                }
            }
            "assistant" if !self.streamed => {
                let content = v.get("message").and_then(|m| m.get("content")).and_then(Value::as_array);
                let text: String = content
                    .map(|c| {
                        c.iter()
                            .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
                            .filter_map(|b| b.get("text").and_then(Value::as_str))
                            .collect()
                    })
                    .unwrap_or_default();
                if text.is_empty() {
                    return Vec::new();
                }
                self.text.push_str(&text);
                vec![Event::Delta(text)]
            }
            "result" => {
                let text = std::mem::take(&mut self.text);
                self.streamed = false;
                let ok = v.get("subtype").and_then(Value::as_str) == Some("success") && v.get("is_error").and_then(Value::as_bool) != Some(true);
                let result = v.get("result").and_then(Value::as_str).unwrap_or_default();
                if ok {
                    vec![Event::Done { text: if result.trim().is_empty() { text } else { result.to_owned() } }]
                } else {
                    let said = if result.trim().is_empty() { v.get("subtype").and_then(Value::as_str).unwrap_or_default() } else { result };
                    vec![Event::Failed(short(said))]
                }
            }
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn args_lock_tools_and_resume() {
        let a = args("sonnet", Some("high"), Some("abc"));
        let at = |flag: &str| a.iter().position(|x| x == flag).unwrap();
        assert_eq!(a.get(at("--tools") + 1).map(String::as_str), Some(""));
        assert_eq!(a.get(at("--resume") + 1).map(String::as_str), Some("abc"));
        assert_eq!(a.get(at("--effort") + 1).map(String::as_str), Some("high"));
        assert_eq!(a.get(at("--model") + 1).map(String::as_str), Some("sonnet"));
        let bare = args("", None, None);
        assert!(!bare.iter().any(|x| x == "--model" || x == "--effort" || x == "--resume"));
    }

    #[test]
    fn args_leave_out_the_users_claude_code_setup() {
        // The user's CLAUDE.md, hooks, plugins and output style would change how answers read.
        assert!(args("sonnet", None, None).iter().any(|x| x == "--safe-mode"));
        assert!(args("haiku", None, Some("abc")).iter().any(|x| x == "--safe-mode"));
    }

    #[test]
    fn user_line_escapes() {
        let line = user_line("say \"hi\"\nthen\u{2028}stop");
        assert!(!line.contains('\n'));
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["message"]["content"][0]["text"], "say \"hi\"\nthen\u{2028}stop");
    }

    #[test]
    fn control_lines_are_json() {
        let v: Value = serde_json::from_str(&set_model_line("r1", "opus")).unwrap();
        assert_eq!(
            (v["request_id"].as_str(), v["request"]["subtype"].as_str(), v["request"]["model"].as_str()),
            (Some("r1"), Some("set_model"), Some("opus"))
        );
        let v: Value = serde_json::from_str(&interrupt_line("r2")).unwrap();
        assert_eq!(v["request"]["subtype"], "interrupt");
    }

    #[test]
    fn fixture_decodes_to_started_deltas_done() {
        let mut d = ClaudeDecoder::default();
        let events: Vec<Event> = include_str!("../../tests/fixtures/claude-stream.jsonl").lines().flat_map(|l| d.line(l)).collect();
        assert!(matches!(events.first(), Some(Event::Started { .. })), "{events:?}");
        let deltas: Vec<&str> = events.iter().filter_map(|e| if let Event::Delta(d) = e { Some(d.as_str()) } else { None }).collect();
        assert_eq!(deltas, ["o", "k"], "streamed deltas, the whole message not added again");
        match events.last() {
            Some(Event::Done { text }) => assert_eq!(text.trim(), "ok"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn garbage_lines_ignored() {
        let mut d = ClaudeDecoder::default();
        for line in ["running 1 test", "{", "", "[1,2]", r#"{"type":7}"#] {
            assert!(d.line(line).is_empty(), "{line}");
        }
    }

    #[test]
    fn error_result_is_failed() {
        let mut d = ClaudeDecoder::default();
        assert_eq!(d.line(r#"{"type":"result","subtype":"error_during_execution","result":"x"}"#), [Event::Failed("x".into())]);
        assert_eq!(
            d.line(r#"{"type":"result","subtype":"success","is_error":true,"result":"Not logged in"}"#),
            [Event::Failed("Not logged in".into())]
        );
    }

    #[test]
    fn whole_message_without_deltas_still_answers() {
        let mut d = ClaudeDecoder::default();
        assert_eq!(d.line(r#"{"type":"assistant","message":{"content":[{"type":"text","text":"hi"}]}}"#), [Event::Delta("hi".into())]);
        assert_eq!(d.line(r#"{"type":"result","subtype":"success","result":""}"#), [Event::Done { text: "hi".into() }]);
    }
}
