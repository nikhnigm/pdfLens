//! A long-running provider session for one Ask conversation (ADR 0002): the Claude CLI in
//! stream-json mode or `codex app-server`, kept running so the document is sent once. A writer
//! thread feeds its stdin, a reader thread turns its stdout into [`Event`]s, and a watchdog ends
//! a turn that runs too long. Dropping the session kills the program.

use crate::protocol::{Event, claude, codex};
use crate::run::{WorkDir, excerpt, spawn};
use crate::{AiError, Invocation, ProviderConfig, ProviderKind};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::Child;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long one answer may take.
pub const ASK_TIMEOUT: Duration = Duration::from_secs(600);

/// The longest output line read; longer lines are dropped.
const MAX_LINE: usize = 1024 * 1024;

/// How much of the program's stderr is kept (its end).
const MAX_STDERR: usize = 2 * 1024;

/// How often the watchdog looks.
const WATCH: Duration = Duration::from_millis(100);

/// Which provider a session runs, and how.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionSpec {
    /// Claude or Codex; custom commands answer one question at a time ([`one_shot`]).
    pub kind: ProviderKind,
    /// The program's path; empty finds `claude` or `codex` on PATH.
    pub program: String,
    pub model: String,
    pub effort: Option<String>,
    /// The session (Claude) or thread (Codex) to resume.
    pub resume: Option<String>,
    /// How long one answer may take.
    pub timeout: Duration,
    /// Replaces the provider's arguments: a fake provider in tests.
    #[cfg(test)]
    pub test_args: Option<Vec<String>>,
}

impl SessionSpec {
    /// A spec for `kind` with the default time limit.
    pub fn new(kind: ProviderKind, program: &str, model: &str, effort: Option<&str>, resume: Option<&str>) -> Self {
        Self {
            kind,
            program: program.to_owned(),
            model: model.to_owned(),
            effort: effort.map(str::to_owned),
            resume: resume.map(str::to_owned),
            timeout: ASK_TIMEOUT,
            #[cfg(test)]
            test_args: None,
        }
    }
}

/// State the reader, the writer side and the watchdog share.
#[derive(Default)]
struct Shared {
    session: Option<String>,
    /// When the running turn started; `None` between turns.
    turn: Option<Instant>,
    /// A Codex question sent before its thread had started.
    queued: Option<(String, String, Option<String>)>,
}

type ToChild = Arc<Mutex<Option<Sender<String>>>>;

/// A running provider session.
pub struct Session {
    kind: ProviderKind,
    child: Child,
    /// The program's input. Dropping the last sender closes it, which ends a program that a
    /// wrapper started (killing the wrapper alone leaves it), so the reader shares this one.
    to_child: ToChild,
    events: Receiver<Event>,
    /// For failures noticed here rather than by the reader.
    events_in: Sender<Event>,
    /// The program's output ended: it is gone.
    ended: Arc<AtomicBool>,
    tail: Arc<Mutex<Vec<u8>>>,
    shared: Arc<Mutex<Shared>>,
    codex: Arc<Mutex<codex::CodexClient>>,
    closing: Arc<AtomicBool>,
    next_request: AtomicU64,
    _dir: WorkDir,
}

impl Session {
    /// Starts the provider. `instructions` are Codex's developer instructions; Claude reads them
    /// in the first message instead.
    pub fn start(spec: &SessionSpec, instructions: &str) -> Result<Session, AiError> {
        let program = |default: &str| if spec.program.trim().is_empty() { default.to_owned() } else { spec.program.trim().to_owned() };
        #[allow(unused_mut)]
        let (mut inv, kind) = match spec.kind {
            ProviderKind::Claude => (
                Invocation { program: program("claude"), args: claude::args(&spec.model, spec.effort.as_deref(), spec.resume.as_deref()) },
                ProviderKind::Claude,
            ),
            ProviderKind::Codex => (Invocation { program: program("codex"), args: codex::args() }, ProviderKind::Codex),
            ProviderKind::Custom => return Err(AiError::BadCommand("custom commands answer one question at a time".into())),
        };
        #[cfg(test)]
        if let Some(args) = &spec.test_args {
            inv.args = args.clone();
        }
        let dir = WorkDir::new()?;
        let mut child = spawn(&inv, &dir.0)?;
        let (Some(stdin), Some(stdout), Some(stderr)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(AiError::Io(std::io::Error::other("the provider's pipes could not be opened")));
        };
        let (sender, lines) = mpsc::channel::<String>();
        let to_child: ToChild = Arc::new(Mutex::new(Some(sender)));
        let ended = Arc::new(AtomicBool::new(false));
        let (events_out, events) = mpsc::channel::<Event>();
        let shared = Arc::new(Mutex::new(Shared { session: spec.resume.clone(), ..Shared::default() }));
        let codex_client = Arc::new(Mutex::new(codex::CodexClient::default()));
        let closing = Arc::new(AtomicBool::new(false));
        let tail = Arc::new(Mutex::new(Vec::new()));
        spawn_thread("pdfcraft-ask-writer", move || writer(stdin, lines))?;
        {
            let tail = tail.clone();
            spawn_thread("pdfcraft-ask-stderr", move || keep_tail(stderr, &tail))?;
        }
        {
            let ctx = ReaderCtx {
                kind,
                shared: shared.clone(),
                codex: codex_client.clone(),
                to_child: to_child.clone(),
                events: events_out.clone(),
                tail: tail.clone(),
                closing: closing.clone(),
                ended: ended.clone(),
            };
            spawn_thread("pdfcraft-ask-reader", move || reader(stdout, ctx))?;
        }
        {
            let (shared, events, closing, timeout) = (shared.clone(), events_out.clone(), closing.clone(), spec.timeout);
            spawn_thread("pdfcraft-ask-watchdog", move || watchdog(&shared, &events, &closing, timeout))?;
        }
        if kind == ProviderKind::Codex
            && let Ok(mut c) = codex_client.lock()
        {
            let cwd = dir.0.to_string_lossy().into_owned();
            let open = match spec.resume.as_deref() {
                Some(id) => c.thread_resume(id, &spec.model, &cwd),
                None => c.thread_start(&spec.model, &cwd, instructions),
            };
            for line in [c.initialize(), c.initialized_note(), open] {
                send_line(&to_child, line);
            }
        }
        Ok(Session {
            kind,
            child,
            to_child,
            events,
            events_in: events_out,
            ended,
            tail,
            shared,
            codex: codex_client,
            closing,
            next_request: AtomicU64::new(0),
            _dir: dir,
        })
    }

    fn write(&self, line: String) {
        send_line(&self.to_child, line);
    }

    /// When the program is gone, the answer just asked for fails now instead of at the timeout.
    fn fail_if_ended(&self) {
        // The reader sets `ended` before it takes the turn; this runs after the turn was set. One
        // of the two finds it, under the lock, and only that one reports.
        if !self.ended.load(Ordering::SeqCst) {
            return;
        }
        let running = self.shared.lock().map(|mut s| s.turn.take().is_some() | s.queued.take().is_some()).unwrap_or(false);
        if running {
            let said = self.tail.lock().map(|t| excerpt(&t)).unwrap_or_default();
            let _ = self.events_in.send(Event::Failed(format!("The provider stopped: {said}")));
        }
    }

    /// Sends a question; its answer arrives as events.
    pub fn send(&self, text: &str, model: &str, effort: Option<&str>) {
        if let Ok(mut s) = self.shared.lock() {
            s.turn = Some(Instant::now());
        }
        match self.kind {
            ProviderKind::Codex => {
                let line = self.codex.lock().ok().and_then(|mut c| c.turn_start(text, model, effort));
                match line {
                    Some(line) => self.write(line),
                    None => {
                        if let Ok(mut s) = self.shared.lock() {
                            s.queued = Some((text.to_owned(), model.to_owned(), effort.map(str::to_owned)));
                        }
                    }
                }
            }
            _ => self.write(claude::user_line(text)),
        }
        self.fail_if_ended();
    }

    fn request_id(&self) -> String {
        format!("pdflens-{}", self.next_request.fetch_add(1, Ordering::Relaxed))
    }

    /// Switches model for the next answers; `false` when the provider can't do that live.
    pub fn set_model(&self, model: &str) -> bool {
        match self.kind {
            // Codex takes the model with each turn.
            ProviderKind::Codex => true,
            _ => {
                self.write(claude::set_model_line(&self.request_id(), model));
                true
            }
        }
    }

    /// Asks the provider to stop the answer it is giving.
    pub fn interrupt(&self) {
        match self.kind {
            ProviderKind::Codex => {
                if let Some(line) = self.codex.lock().ok().and_then(|mut c| c.turn_interrupt()) {
                    self.write(line);
                }
            }
            _ => self.write(claude::interrupt_line(&self.request_id())),
        }
        self.fail_if_ended();
    }

    /// What the provider said, in order.
    pub fn events(&self) -> &Receiver<Event> {
        &self.events
    }

    /// The provider's session or thread id, once it said it.
    pub fn session_id(&self) -> Option<String> {
        self.shared.lock().ok().and_then(|s| s.session.clone())
    }

    /// Whether an answer is running.
    pub fn busy(&self) -> bool {
        self.shared.lock().ok().is_some_and(|s| s.turn.is_some())
    }

    /// The program's process id.
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// Waits up to `limit` for the program to exit; whether it did.
    #[cfg(test)]
    fn wait_exit(&mut self, limit: Duration) -> bool {
        let start = Instant::now();
        while start.elapsed() < limit {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.closing.store(true, Ordering::Relaxed);
        // Closes the program's input: the writer's channel has no sender left.
        if let Ok(mut tx) = self.to_child.lock() {
            *tx = None;
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn send_line(to_child: &ToChild, line: String) {
    if let Ok(tx) = to_child.lock()
        && let Some(tx) = tx.as_ref()
    {
        let _ = tx.send(line);
    }
}

fn spawn_thread(name: &str, work: impl FnOnce() + Send + 'static) -> Result<(), AiError> {
    std::thread::Builder::new().name(name.to_owned()).spawn(work).map(|_| ()).map_err(AiError::Io)
}

fn writer(mut stdin: std::process::ChildStdin, lines: Receiver<String>) {
    for line in lines {
        if stdin.write_all(line.as_bytes()).and_then(|()| stdin.write_all(b"\n")).and_then(|()| stdin.flush()).is_err() {
            return;
        }
    }
}

fn keep_tail(mut pipe: impl Read, tail: &Mutex<Vec<u8>>) {
    let mut chunk = [0u8; 4096];
    while let Ok(n) = pipe.read(&mut chunk) {
        let Some(read) = chunk.get(..n).filter(|r| !r.is_empty()) else { return };
        if let Ok(mut t) = tail.lock() {
            t.extend_from_slice(read);
            let excess = t.len().saturating_sub(MAX_STDERR);
            t.drain(..excess);
        }
    }
}

struct ReaderCtx {
    kind: ProviderKind,
    shared: Arc<Mutex<Shared>>,
    codex: Arc<Mutex<codex::CodexClient>>,
    to_child: ToChild,
    events: Sender<Event>,
    tail: Arc<Mutex<Vec<u8>>>,
    closing: Arc<AtomicBool>,
    ended: Arc<AtomicBool>,
}

/// Reads lines of at most [`MAX_LINE`] bytes; longer ones are skipped without being kept whole.
fn read_line(r: &mut impl BufRead, line: &mut Vec<u8>) -> std::io::Result<bool> {
    line.clear();
    let mut too_long = false;
    loop {
        let buf = r.fill_buf()?;
        if buf.is_empty() {
            return Ok(!line.is_empty() || too_long);
        }
        let (part, done) = match buf.iter().position(|b| *b == b'\n') {
            Some(i) => (buf.get(..i).unwrap_or_default(), Some(i.saturating_add(1))),
            None => (buf, None),
        };
        if !too_long && line.len().saturating_add(part.len()) <= MAX_LINE {
            line.extend_from_slice(part);
        } else {
            too_long = true;
            line.clear();
        }
        let used = done.unwrap_or(buf.len());
        r.consume(used);
        if done.is_some() {
            return Ok(true);
        }
    }
}

fn reader(stdout: std::process::ChildStdout, ctx: ReaderCtx) {
    let mut r = BufReader::new(stdout);
    let mut line = Vec::new();
    let mut decoder = claude::ClaudeDecoder::default();
    while let Ok(true) = read_line(&mut r, &mut line) {
        let text = String::from_utf8_lossy(&line);
        let events = match ctx.kind {
            ProviderKind::Codex => {
                let (events, replies) = ctx.codex.lock().map(|mut c| c.line(&text)).unwrap_or_default();
                for reply in replies {
                    send_line(&ctx.to_child, reply);
                }
                events
            }
            _ => decoder.line(&text),
        };
        for event in events {
            if let Ok(mut s) = ctx.shared.lock() {
                match &event {
                    Event::Started { session } => {
                        s.session = Some(session.clone());
                        if let Some((q, model, effort)) = s.queued.take()
                            && let Some(turn) = ctx.codex.lock().ok().and_then(|mut c| c.turn_start(&q, &model, effort.as_deref()))
                        {
                            send_line(&ctx.to_child, turn);
                        }
                    }
                    Event::Done { .. } | Event::Failed(_) => s.turn = None,
                    Event::Delta(_) => {}
                }
            }
            if ctx.events.send(event).is_err() {
                return;
            }
        }
    }
    // The program ended. Mid-answer, that is the answer's failure; a later question fails at once.
    ctx.ended.store(true, Ordering::SeqCst);
    if ctx.closing.load(Ordering::Relaxed) {
        return;
    }
    let running = ctx.shared.lock().map(|mut s| s.turn.take().is_some() | s.queued.take().is_some()).unwrap_or(false);
    if running {
        // Its stderr reader may still be finishing.
        std::thread::sleep(Duration::from_millis(50));
        let said = ctx.tail.lock().map(|t| excerpt(&t)).unwrap_or_default();
        let _ = ctx.events.send(Event::Failed(format!("The provider stopped: {said}")));
    }
}

fn watchdog(shared: &Mutex<Shared>, events: &Sender<Event>, closing: &AtomicBool, timeout: Duration) {
    while !closing.load(Ordering::Relaxed) {
        std::thread::sleep(WATCH);
        let late =
            shared.lock().map(|mut s| if s.turn.is_some_and(|t| t.elapsed() >= timeout) { s.turn.take().is_some() } else { false }).unwrap_or(false);
        if late && events.send(Event::Failed(AiError::Timeout(timeout.as_secs()).to_string())).is_err() {
            return;
        }
    }
}

/// A custom command's answer: the whole prompt on stdin, the answer from stdout, within
/// [`ASK_TIMEOUT`].
pub fn one_shot(cfg: &ProviderConfig, prompt: &str, cancel: &AtomicBool) -> Result<String, AiError> {
    crate::run(&crate::invocation(cfg)?, prompt, ASK_TIMEOUT, cancel)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    /// The marker filter that turns a test below into a fake provider.
    const FAKE: &str = "pdflens-fake-provider";

    /// Whether this run is a fake provider; if so, ends the test harness's "test … " line first
    /// so the provider's first line stands alone.
    fn faking() -> bool {
        let fake = std::env::args().any(|a| a == FAKE);
        if fake {
            let _ = writeln!(std::io::stdout().lock());
        }
        fake
    }

    fn say(v: Value) {
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{v}");
        let _ = out.flush();
    }

    /// Acts as `claude` in stream-json mode when run with the [`FAKE`] filter.
    #[test]
    fn fake_claude() {
        if !faking() {
            return;
        }
        let mut started = false;
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
            if v["type"] == "control_request" {
                continue;
            }
            let text = v["message"]["content"][0]["text"].as_str().unwrap_or_default().to_owned();
            if text == "die" {
                eprintln!("fake provider crashed");
                std::process::exit(3);
            }
            if text == "hang" {
                continue;
            }
            if text == "pid" {
                say(json!({"type":"result","subtype":"success","result":std::process::id().to_string()}));
                continue;
            }
            if !started {
                say(json!({"type":"system","subtype":"init","session_id":"fake-session"}));
                started = true;
            }
            say(json!({"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"ok: "}}}));
            say(json!({"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":text}}}));
            say(json!({"type":"result","subtype":"success","result":format!("ok: {text}")}));
        }
    }

    /// Acts as `codex app-server` when run with the [`FAKE`] filter; asks for an approval before
    /// each answer and exits unless it is declined.
    #[test]
    fn fake_codex() {
        if !faking() {
            return;
        }
        let mut lines = std::io::stdin().lock().lines().map_while(Result::ok);
        while let Some(line) = lines.next() {
            let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
            let id = v["id"].clone();
            match v["method"].as_str().unwrap_or_default() {
                "initialize" => say(json!({"jsonrpc":"2.0","id":id,"result":{}})),
                "thread/start" | "thread/resume" => say(json!({"jsonrpc":"2.0","id":id,"result":{"thread":{"id":"fake-thread"}}})),
                "turn/start" => {
                    say(json!({"jsonrpc":"2.0","id":900,"method":"item/commandExecution/requestApproval","params":{}}));
                    let reply: Value = lines.next().and_then(|l| serde_json::from_str(&l).ok()).unwrap_or(Value::Null);
                    if reply["result"]["decision"] != "decline" {
                        std::process::exit(4);
                    }
                    let text = v["params"]["input"][0]["text"].as_str().unwrap_or_default().to_owned();
                    say(json!({"jsonrpc":"2.0","id":id,"result":{"turn":{"id":"t1"}}}));
                    say(json!({"jsonrpc":"2.0","method":"item/agentMessage/delta","params":{"delta":format!("ok: {text}")}}));
                    say(json!({"jsonrpc":"2.0","method":"turn/completed","params":{"turn":{"id":"t1","status":"completed"}}}));
                }
                _ => {}
            }
        }
    }

    fn fake(kind: ProviderKind, test: &str) -> SessionSpec {
        let mut spec = SessionSpec::new(kind, &std::env::current_exe().unwrap().to_string_lossy(), "", None, None);
        spec.test_args = Some([test, FAKE, "--exact", "--nocapture", "--test-threads=1"].map(String::from).into());
        spec
    }

    /// The next answer (or failure), skipping deltas and session ids.
    fn answer(s: &Session) -> Event {
        loop {
            match s.events().recv_timeout(Duration::from_secs(30)).unwrap() {
                Event::Delta(_) | Event::Started { .. } => {}
                other => return other,
            }
        }
    }

    #[test]
    fn claude_session_answers_two_turns_in_one_process() {
        let s = Session::start(&fake(ProviderKind::Claude, "session::tests::fake_claude"), "").unwrap();
        let pid = s.pid();
        s.send("a", "", None);
        assert_eq!(answer(&s), Event::Done { text: "ok: a".into() });
        s.send("b", "", None);
        assert_eq!(answer(&s), Event::Done { text: "ok: b".into() });
        assert_eq!(s.pid(), pid);
        assert_eq!(s.session_id().as_deref(), Some("fake-session"));
        assert!(!s.busy());
    }

    /// Whether process `pid` is still running.
    fn alive(pid: u32) -> bool {
        if cfg!(windows) {
            let out = std::process::Command::new("tasklist").args(["/FI", &format!("PID eq {pid}"), "/NH"]).output().unwrap();
            String::from_utf8_lossy(&out.stdout).contains(&pid.to_string())
        } else {
            std::process::Command::new("kill").args(["-0", &pid.to_string()]).status().is_ok_and(|s| s.success())
        }
    }

    #[test]
    fn dropping_session_kills_child() {
        let mut s = Session::start(&fake(ProviderKind::Claude, "session::tests::fake_claude"), "").unwrap();
        s.send("hang", "", None);
        assert!(!s.wait_exit(Duration::from_millis(300)), "still running");
        let pid = s.pid();
        assert!(alive(pid));
        drop(s);
        assert!(!alive(pid), "the provider ends with its session");
    }

    #[test]
    fn question_after_provider_died_fails_at_once() {
        let s = Session::start(&fake(ProviderKind::Claude, "session::tests::fake_claude"), "").unwrap();
        s.send("die", "", None);
        assert!(matches!(answer(&s), Event::Failed(_)));
        // Between answers the program is gone: the next question fails now, not at the timeout.
        s.send("again", "", None);
        assert!(matches!(answer(&s), Event::Failed(m) if m.contains("stopped")));
        assert!(!s.busy());
        s.interrupt();
        assert!(s.events().try_recv().is_err(), "nothing running, nothing to fail");
    }

    #[test]
    fn dropping_session_ends_provider_behind_a_wrapper() {
        // A CLI started through a wrapper (cmd.exe, a shell, node): killing the wrapper leaves
        // the real program, which ends only when its input closes.
        let mut spec = fake(ProviderKind::Claude, "session::tests::fake_claude");
        let exe = std::env::current_exe().unwrap().to_string_lossy().into_owned();
        let mut args: Vec<String> = spec.test_args.take().unwrap();
        if cfg!(windows) {
            spec.program = "cmd".into();
            args.splice(0..0, ["/C".to_owned(), exe]);
        } else {
            spec.program = "sh".into();
            args.splice(0..0, ["-c".to_owned(), "\"$@\"; :".to_owned(), "sh".to_owned(), exe]);
        }
        spec.test_args = Some(args);
        let s = Session::start(&spec, "").unwrap();
        s.send("pid", "", None);
        let Event::Done { text } = answer(&s) else { panic!("no pid") };
        let pid: u32 = text.trim().parse().unwrap();
        assert!(alive(pid));
        drop(s);
        let start = Instant::now();
        while alive(pid) && start.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(!alive(pid), "the program behind the wrapper ends with the session");
    }

    #[test]
    fn child_death_mid_turn_is_failed() {
        let s = Session::start(&fake(ProviderKind::Claude, "session::tests::fake_claude"), "").unwrap();
        s.send("die", "", None);
        match answer(&s) {
            Event::Failed(m) => assert!(m.contains("fake provider crashed"), "{m}"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn slow_answer_times_out() {
        let mut spec = fake(ProviderKind::Claude, "session::tests::fake_claude");
        spec.timeout = Duration::from_millis(300);
        let s = Session::start(&spec, "").unwrap();
        s.send("hang", "", None);
        assert!(matches!(answer(&s), Event::Failed(m) if m.contains("didn't answer")));
        assert!(!s.busy());
    }

    #[test]
    fn codex_session_declines_approval() {
        let s = Session::start(&fake(ProviderKind::Codex, "session::tests::fake_codex"), "instructions").unwrap();
        // Sent before the thread has started: queued until it has.
        s.send("q", "", None);
        assert_eq!(answer(&s), Event::Done { text: "ok: q".into() });
        assert_eq!(s.session_id().as_deref(), Some("fake-thread"));
        s.send("r", "gpt-x", Some("high"));
        assert_eq!(answer(&s), Event::Done { text: "ok: r".into() });
    }

    #[test]
    fn custom_has_no_session() {
        let spec = SessionSpec::new(ProviderKind::Custom, "", "", None, None);
        assert!(matches!(Session::start(&spec, ""), Err(AiError::BadCommand(_))));
    }

    #[test]
    fn long_lines_are_dropped_not_kept() {
        let mut data = vec![b'x'; MAX_LINE + 10];
        data.extend_from_slice(b"\nshort\n");
        let mut r = std::io::Cursor::new(data);
        let mut line = Vec::new();
        assert!(read_line(&mut r, &mut line).unwrap());
        assert!(line.is_empty());
        assert!(read_line(&mut r, &mut line).unwrap());
        assert_eq!(line, b"short");
        assert!(!read_line(&mut r, &mut line).unwrap());
    }
}
