//! Codex's app server: `codex app-server`, JSON-RPC 2.0 with one message per line. Ask starts or
//! resumes a thread in Codex's read-only sandbox with approvals off, sends each question as a
//! turn, and reads the answer from `item/agentMessage/delta` and `turn/completed`. Anything the
//! server asks of the client (approvals, user input) is declined: Ask never lets it act.

use super::{Event, short};
use serde_json::{Value, json};
use std::collections::HashMap;

/// The arguments that start the app server.
pub fn args() -> Vec<String> {
    vec!["app-server".to_owned()]
}

/// What a request we sent was for, to read its response.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pending {
    Initialize,
    Thread,
    Turn,
    Other,
}

/// The client side of one app-server connection.
#[derive(Debug, Default)]
pub struct CodexClient {
    next_id: u64,
    pending: HashMap<u64, Pending>,
    thread: Option<String>,
    turn: Option<String>,
    text: String,
}

impl CodexClient {
    fn request(&mut self, kind: Pending, method: &str, params: Value) -> String {
        self.next_id = self.next_id.saturating_add(1);
        self.pending.insert(self.next_id, kind);
        json!({"jsonrpc": "2.0", "id": self.next_id, "method": method, "params": params}).to_string()
    }

    /// The first request on a connection.
    pub fn initialize(&mut self) -> String {
        let info = json!({"clientInfo": {"name": "pdflens", "version": env!("CARGO_PKG_VERSION")}});
        self.request(Pending::Initialize, "initialize", info)
    }

    /// The notification that follows the initialize response.
    pub fn initialized_note(&self) -> String {
        json!({"jsonrpc": "2.0", "method": "initialized"}).to_string()
    }

    /// Starts a thread: read-only sandbox, no approvals, Ask's instructions.
    pub fn thread_start(&mut self, model: &str, cwd: &str, instructions: &str) -> String {
        let mut params = json!({"cwd": cwd, "sandbox": "read-only", "approvalPolicy": "never", "developerInstructions": instructions});
        if !model.trim().is_empty() {
            params["model"] = json!(model.trim());
        }
        self.request(Pending::Thread, "thread/start", params)
    }

    /// Resumes the thread `id` (saved from an earlier [`Event::Started`]).
    pub fn thread_resume(&mut self, id: &str, model: &str, cwd: &str) -> String {
        let mut params = json!({"threadId": id, "cwd": cwd, "sandbox": "read-only", "approvalPolicy": "never"});
        if !model.trim().is_empty() {
            params["model"] = json!(model.trim());
        }
        self.request(Pending::Thread, "thread/resume", params)
    }

    /// A question as a turn of the current thread; `None` before the thread has started.
    pub fn turn_start(&mut self, text: &str, model: &str, effort: Option<&str>) -> Option<String> {
        let thread = self.thread.clone()?;
        let mut params = json!({"threadId": thread, "input": [{"type": "text", "text": text}]});
        if !model.trim().is_empty() {
            params["model"] = json!(model.trim());
        }
        if let Some(e) = effort.map(str::trim).filter(|e| !e.is_empty()) {
            params["effort"] = json!(e);
        }
        self.text.clear();
        Some(self.request(Pending::Turn, "turn/start", params))
    }

    /// Stops the running turn; `None` when there is none.
    pub fn turn_interrupt(&mut self) -> Option<String> {
        let (thread, turn) = (self.thread.clone()?, self.turn.clone()?);
        Some(self.request(Pending::Other, "turn/interrupt", json!({"threadId": thread, "turnId": turn})))
    }

    /// The thread id, once started.
    pub fn thread(&self) -> Option<&str> {
        self.thread.as_deref()
    }

    /// The events in one server line, and the lines to send back (answers to its requests).
    pub fn line(&mut self, line: &str) -> (Vec<Event>, Vec<String>) {
        let Ok(v) = serde_json::from_str::<Value>(line.trim()) else { return (Vec::new(), Vec::new()) };
        let method = v.get("method").and_then(Value::as_str);
        match (v.get("id"), method) {
            // A request from the server: decline it.
            (Some(id), Some(method)) => (Vec::new(), vec![decline(id, method)]),
            (Some(id), None) => (self.response(id, &v), Vec::new()),
            (None, Some(method)) => (self.notification(method, v.get("params").unwrap_or(&Value::Null)), Vec::new()),
            (None, None) => (Vec::new(), Vec::new()),
        }
    }

    fn response(&mut self, id: &Value, v: &Value) -> Vec<Event> {
        let Some(kind) = id.as_u64().and_then(|id| self.pending.remove(&id)) else { return Vec::new() };
        if let Some(err) = v.get("error") {
            let message = err.get("message").and_then(Value::as_str).unwrap_or("request failed");
            return match kind {
                Pending::Other => Vec::new(),
                _ => vec![Event::Failed(short(message))],
            };
        }
        let result = v.get("result").unwrap_or(&Value::Null);
        match kind {
            Pending::Thread => match result.get("thread").and_then(|t| t.get("id")).and_then(Value::as_str) {
                Some(id) => {
                    self.thread = Some(id.to_owned());
                    vec![Event::Started { session: id.to_owned() }]
                }
                None => vec![Event::Failed(short("Codex started no thread."))],
            },
            Pending::Turn => {
                self.turn = result.get("turn").and_then(|t| t.get("id")).and_then(Value::as_str).map(str::to_owned);
                Vec::new()
            }
            Pending::Initialize | Pending::Other => Vec::new(),
        }
    }

    fn notification(&mut self, method: &str, params: &Value) -> Vec<Event> {
        match method {
            "item/agentMessage/delta" => match params.get("delta").and_then(Value::as_str) {
                Some(d) if !d.is_empty() => {
                    self.text.push_str(d);
                    vec![Event::Delta(d.to_owned())]
                }
                _ => Vec::new(),
            },
            "turn/completed" => {
                self.turn = None;
                let turn = params.get("turn");
                let status = turn.and_then(|t| t.get("status")).and_then(Value::as_str).unwrap_or("completed");
                let text = std::mem::take(&mut self.text);
                match status {
                    "completed" => vec![Event::Done { text }],
                    "interrupted" => vec![Event::Failed("The answer was stopped.".to_owned())],
                    _ => {
                        let message =
                            turn.and_then(|t| t.get("error")).and_then(|e| e.get("message")).and_then(Value::as_str).unwrap_or("The turn failed.");
                        vec![Event::Failed(short(message))]
                    }
                }
            }
            "error" if params.get("willRetry").and_then(Value::as_bool) != Some(true) => {
                let message = params.get("error").and_then(|e| e.get("message")).and_then(Value::as_str).unwrap_or("Codex reported an error.");
                vec![Event::Failed(short(message))]
            }
            _ => Vec::new(),
        }
    }
}

/// The answer to a server request: approvals are declined, anything else is refused.
fn decline(id: &Value, method: &str) -> String {
    if method.ends_with("requestApproval") || method.ends_with("Approval") {
        json!({"jsonrpc": "2.0", "id": id, "result": {"decision": "decline"}}).to_string()
    } else {
        json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "PdfLens Ask doesn't allow this."}}).to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixture_round_trip() {
        let mut c = CodexClient::default();
        // The fixture's client lines are what we send; check ours match in method and order.
        let mut sent: Vec<String> = Vec::new();
        let mut events = Vec::new();
        for line in include_str!("../../tests/fixtures/codex-app-server.jsonl").lines() {
            if let Some(client) = line.strip_prefix("C ") {
                let v: Value = serde_json::from_str(client).unwrap();
                let ours = match v["method"].as_str().unwrap() {
                    "initialize" => c.initialize(),
                    "initialized" => c.initialized_note(),
                    "thread/start" => c.thread_start("", "C:/tmp", "instructions"),
                    "turn/start" => c.turn_start("Reply with: ok", "", None).unwrap(),
                    other => panic!("unexpected client line {other}"),
                };
                let ours: Value = serde_json::from_str(&ours).unwrap();
                assert_eq!(ours["method"], v["method"]);
                sent.push(ours["method"].as_str().unwrap().to_owned());
            } else if let Some(server) = line.strip_prefix("S ") {
                events.extend(c.line(server).0);
            }
        }
        assert_eq!(sent, ["initialize", "initialized", "thread/start", "turn/start"]);
        assert!(matches!(events.first(), Some(Event::Started { .. })), "{events:?}");
        assert!(events.iter().any(|e| matches!(e, Event::Delta(_))));
        match events.last() {
            Some(Event::Done { text }) => assert_eq!(text.trim(), "ok"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn approval_request_declined() {
        let mut c = CodexClient::default();
        let (events, replies) = c.line(r#"{"jsonrpc":"2.0","id":42,"method":"item/commandExecution/requestApproval","params":{}}"#);
        assert!(events.is_empty());
        let r: Value = serde_json::from_str(&replies[0]).unwrap();
        assert_eq!((r["id"].as_u64(), r["result"]["decision"].as_str()), (Some(42), Some("decline")));
        let (_, replies) = c.line(r#"{"jsonrpc":"2.0","id":"x","method":"item/tool/call","params":{}}"#);
        let r: Value = serde_json::from_str(&replies[0]).unwrap();
        assert_eq!((r["id"].as_str(), r["error"]["code"].as_i64()), (Some("x"), Some(-32601)));
    }

    #[test]
    fn turn_needs_a_thread() {
        let mut c = CodexClient::default();
        assert!(c.turn_start("q", "", None).is_none());
        assert!(c.turn_interrupt().is_none());
    }

    #[test]
    fn turn_carries_model_and_effort() {
        let mut c = CodexClient::default();
        let start = c.thread_start("gpt-x", "C:/w", "i");
        let id = serde_json::from_str::<Value>(&start).unwrap()["id"].clone();
        let (events, _) = c.line(&json!({"jsonrpc":"2.0","id":id,"result":{"thread":{"id":"th1"}}}).to_string());
        assert_eq!(events, [Event::Started { session: "th1".into() }]);
        let turn: Value = serde_json::from_str(&c.turn_start("q", "gpt-y", Some("high")).unwrap()).unwrap();
        assert_eq!(
            (turn["params"]["threadId"].as_str(), turn["params"]["model"].as_str(), turn["params"]["effort"].as_str()),
            (Some("th1"), Some("gpt-y"), Some("high"))
        );
    }

    #[test]
    fn failures_become_failed() {
        let mut c = CodexClient::default();
        let start = c.thread_resume("gone", "", "C:/w");
        let id = serde_json::from_str::<Value>(&start).unwrap()["id"].clone();
        let (events, _) = c.line(&json!({"jsonrpc":"2.0","id":id,"error":{"code":-1,"message":"no rollout found"}}).to_string());
        assert_eq!(events, [Event::Failed("no rollout found".into())]);
        let (events, _) = c.line(r#"{"jsonrpc":"2.0","method":"turn/completed","params":{"threadId":"t","turn":{"id":"u","items":[],"status":"failed","error":{"message":"usage limit"}}}}"#);
        assert_eq!(events, [Event::Failed("usage limit".into())]);
        let (events, _) =
            c.line(r#"{"jsonrpc":"2.0","method":"error","params":{"error":{"message":"retrying"},"willRetry":true,"threadId":"t","turnId":"u"}}"#);
        assert!(events.is_empty());
        let (events, _) = c.line("not json");
        assert!(events.is_empty());
    }
}
