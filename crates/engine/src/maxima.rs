//! Persistent Maxima service: one owned process per [`MaximaService`].
//!
//! The service belongs to one editing session and starts Maxima lazily. It
//! keeps the process, its loaded packages and its definitions alive between
//! calculations, and serializes requests so two callers never mix answers.
//! Each request carries a unique id in its end marker. A request has a
//! deadline, can be cancelled, and is bounded in input and output size. A
//! dead or timed-out child is restarted by the next request; [`MaximaService::reset`]
//! stops the process and clears the session state explicitly.

use std::fmt;
use std::time::Duration;

/// Default executable name from PATH.
pub(crate) const MAXIMA_BIN: &str = "maxima";

/// Seconds before one Maxima call is cancelled (a hung CAS must never freeze
/// the app; async progress is tracked follow-up work).
pub(crate) const MAXIMA_TIMEOUT_S: u64 = 30;

/// Largest stdout/stderr accepted from one Maxima request. Maxima prints the
/// whole expression again, so this is far above any useful answer; a hostile
/// expression that makes it flood output must not exhaust the app's memory.
pub(crate) const MAXIMA_STDOUT_BYTES: usize = 8 * 1024 * 1024;
pub(crate) const MAXIMA_STDERR_BYTES: usize = 1024 * 1024;

/// How long a killed Maxima may keep its output pipes open before the drain
/// threads are detached. A grandchild that inherited the pipes must not make
/// the UI wait forever.
pub(crate) const MAXIMA_DRAIN_GRACE: Duration = Duration::from_secs(2);

/// Longest complete Maxima batch: prelude, all definitions and the command
/// together. Checked before any process starts.
pub(crate) const MAX_MAXIMA_BATCH_BYTES: usize = 4 * 1024 * 1024;

/// Address-space cap (KiB) for Maxima on Unix: a careless or hostile
/// expression (`2^2^40`) must hit a controlled allocation failure instead of
/// taking the machine down before the timeout fires. Applied with `ulimit -v`
/// from `sh`; `pre_exec`/setrlimit would need `unsafe`, which the workspace
/// forbids. Generous for school calculations.
#[cfg(all(unix, not(target_arch = "wasm32")))]
pub(crate) const MAXIMA_MEMORY_LIMIT_KIB: u64 = 2 * 1024 * 1024;

/// Structured Maxima service failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaximaError {
    kind: MaximaErrorKind,
    message: String,
}

/// Why Maxima failed, so callers can tell a timeout from a bad expression.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MaximaErrorKind {
    /// Maxima is missing or cannot start on this platform.
    NotAvailable,
    /// Maxima did not answer within the request timeout.
    Timeout,
    /// The request was cancelled.
    Cancelled,
    /// Maxima output exceeded the response limit.
    OutputTooLarge,
    /// The batch input exceeded the hard size limit.
    InputTooLarge,
    /// Maxima reported an evaluation error or gave no result.
    Evaluation,
    /// The Maxima process died or failed to start.
    Process,
}

/// How a batch handles Maxima's interactive sign questions: lines like
/// "Is 2*a*x+b positive, negative or zero?" that `solve` prints while it
/// waits for an answer on standard input. Unanswered, the process blocks
/// until the request timeout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SignQuestions {
    /// Stop with an error that quotes the question.
    Refuse,
    /// Answer each sign question so the solver finishes with the real
    /// answer. The three-way "positive, negative or zero?" form and the
    /// restricted "positive or zero?", "negative or zero?" and "zero or
    /// nonzero?" forms accept `zero`; "positive or negative?" rejects
    /// `zero`, asks again, and then takes `pos` (giving `x = 1/a^2` for
    /// `1/sqrt(x) = a`). The queued answer lines alternate `zero$` and
    /// `pos$`, so any mix of those forms is answered. `neg` can leave the
    /// equation unsolved. `RealSolve` checks the candidates against the
    /// original equation; plain `solve` and numeric solve return Maxima's
    /// usual result without that check.
    AnswerSigns,
}

impl MaximaError {
    pub(crate) fn new(kind: MaximaErrorKind, message: impl Into<String>) -> Self {
        Self { kind, message: message.into() }
    }

    pub(crate) fn not_available(message: impl Into<String>) -> Self {
        Self::new(MaximaErrorKind::NotAvailable, message)
    }

    pub(crate) fn timeout(message: impl Into<String>) -> Self {
        Self::new(MaximaErrorKind::Timeout, message)
    }

    pub(crate) fn cancelled(message: impl Into<String>) -> Self {
        Self::new(MaximaErrorKind::Cancelled, message)
    }

    pub(crate) fn output_too_large(message: impl Into<String>) -> Self {
        Self::new(MaximaErrorKind::OutputTooLarge, message)
    }

    pub(crate) fn input_too_large(message: impl Into<String>) -> Self {
        Self::new(MaximaErrorKind::InputTooLarge, message)
    }

    pub(crate) fn evaluation(message: impl Into<String>) -> Self {
        Self::new(MaximaErrorKind::Evaluation, message)
    }

    pub(crate) fn process(message: impl Into<String>) -> Self {
        Self::new(MaximaErrorKind::Process, message)
    }

    /// Add a command-level context prefix without losing the failure kind.
    pub(crate) fn with_context(&self, context: impl fmt::Display) -> Self {
        Self { kind: self.kind, message: format!("{context}: {}", self.message) }
    }

    pub fn kind(&self) -> MaximaErrorKind {
        self.kind
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for MaximaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for MaximaError {}

/// Parse a Maxima version from `maxima --version` output.
pub(crate) fn parse_maxima_version(output: &str) -> Option<String> {
    output.lines().find_map(|line| {
        let lower = line.to_ascii_lowercase();
        let start = lower.find("maxima")?;
        let rest = &line[start + "maxima".len()..];
        let start = rest.find(|c: char| c.is_ascii_digit())?;
        let version: String = rest[start..].chars().take_while(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '+')).collect();
        (!version.is_empty()).then_some(version)
    })
}

/// One Maxima process owned by one [`MaximaService`]. Clones share the same
/// process and state, so a clone can cancel a request in flight.
#[derive(Clone)]
pub struct MaximaService {
    inner: std::sync::Arc<imp::Inner>,
}

impl Default for MaximaService {
    fn default() -> Self {
        Self::new()
    }
}

impl MaximaService {
    /// A service for the default `maxima` executable and the 30 second timeout.
    pub fn new() -> Self {
        Self::with_timeout(MAXIMA_BIN, Duration::from_secs(MAXIMA_TIMEOUT_S))
    }

    /// A service for a specific executable, still using the default timeout.
    pub fn with_executable(executable: impl Into<String>) -> Self {
        Self::with_timeout(executable, Duration::from_secs(MAXIMA_TIMEOUT_S))
    }

    /// A service for a specific executable and timeout. The process starts on
    /// the first request (or [`MaximaService::start`]).
    pub fn with_timeout(executable: impl Into<String>, timeout: Duration) -> Self {
        Self { inner: std::sync::Arc::new(imp::Inner::new(executable.into(), timeout)) }
    }

    /// Start the process if needed and return the version reported by the
    /// startup version check.
    pub fn start(&self) -> Result<String, MaximaError> {
        self.inner.start()
    }

    /// Version of the running (or last started) Maxima, if any.
    pub fn version(&self) -> Option<String> {
        self.inner.version()
    }

    /// True while the service owns a live Maxima child.
    pub fn is_running(&self) -> bool {
        self.inner.is_running()
    }

    /// Run one batch expression. Preludes and definitions are loaded once per
    /// process; unchanged state reuses the live session, and changed state
    /// resets it so packages and definitions cannot leak between modes.
    pub fn batch(&self, prelude: &[String], defs: &[String], cmd: &str) -> Result<String, MaximaError> {
        self.batch_with_questions(prelude, defs, cmd, SignQuestions::Refuse)
    }

    /// Run one batch expression with a policy for Maxima's interactive
    /// sign questions. See [`SignQuestions`].
    pub(crate) fn batch_with_questions(
        &self,
        prelude: &[String],
        defs: &[String],
        cmd: &str,
        questions: SignQuestions,
    ) -> Result<String, MaximaError> {
        check_batch_size(prelude, defs, cmd)?;
        self.inner.batch(prelude, defs, cmd, questions)
    }

    /// Run a raw Maxima statement sequence (used for `tex(...)`, which writes
    /// its answer directly to stdout). Returns the stdout lines between the
    /// frame markers.
    pub fn script(&self, prelude: &[String], defs: &[String], body: &str) -> Result<String, MaximaError> {
        check_batch_size(prelude, defs, body)?;
        self.inner.script(prelude, defs, body)
    }

    /// Stop the current process and forget its loaded prelude/definitions.
    /// The next request starts a fresh session.
    pub fn reset(&self) {
        self.inner.reset();
    }

    /// Ask the request in flight (if any) to stop. The request kills its child
    /// and returns a cancellation error; the next request starts a fresh one.
    pub fn cancel(&self) {
        self.inner.cancel();
    }
}

fn check_batch_size(prelude: &[String], defs: &[String], cmd: &str) -> Result<(), MaximaError> {
    let mut len = 0usize;
    for p in prelude {
        let p = p.trim().trim_end_matches(';');
        len = len.saturating_add(p.len()).saturating_add(1);
    }
    len = len.saturating_add("linel:10000$display2d:false$ratprint:false$\n".len());
    for d in defs {
        let d = d.trim().trim_end_matches(';');
        if !d.is_empty() {
            len = len.saturating_add(d.len()).saturating_add(1);
        }
    }
    let cmd = cmd.trim().trim_end_matches(';');
    len = len.saturating_add("MC_RES:(".len()).saturating_add(cmd.len()).saturating_add(")$\nprint(\"MC_END_1\",MC_RES)$\n".len());
    if len > MAX_MAXIMA_BATCH_BYTES {
        return Err(MaximaError::input_too_large(format!("Maxima input is longer than {MAX_MAXIMA_BATCH_BYTES} bytes")));
    }
    Ok(())
}

/// Human-readable text for a failed Maxima batch, from stderr.
fn maxima_error_message(stderr: &str) -> String {
    let t = stderr.trim();
    if t.is_empty() {
        return "Maxima gave no result".to_string();
    }
    // Drop the trailing ECL debug hint line; keep the actual error text.
    let mut message = String::from("Maxima error: ");
    let mut first = true;
    for line in t.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("-- an error")) {
        if !first {
            message.push_str("; ");
        }
        message.push_str(line);
        first = false;
    }
    message
}

/// Structured error for a failed Maxima batch, from stderr.
pub(crate) fn maxima_error(stderr: &str) -> MaximaError {
    MaximaError::evaluation(maxima_error_message(stderr))
}

/// Brackets outside `"strings"` are balanced and correctly nested
/// (`([)]` is NOT balanced: a stack checks each closer against its opener).
fn brackets_balanced(s: &str) -> bool {
    let mut stack: Vec<char> = Vec::new();
    let mut instr = false;
    let mut prev = '\0';
    let mut closed = false;
    for c in s.chars() {
        if instr {
            if c == '"' && prev != '\\' {
                instr = false;
            }
        } else if c == '"' {
            instr = true;
        } else if c == '(' || c == '[' || c == '{' {
            stack.push(c);
        } else if c == ')' || c == ']' || c == '}' {
            let open = stack.pop();
            let want = match c {
                ')' => '(',
                ']' => '[',
                _ => '{',
            };
            if open != Some(want) {
                return false;
            }
            closed = true;
        }
        prev = c;
    }
    !instr && stack.is_empty() && !s.is_empty() && (closed || !s.contains(['(', '[', '{']))
}

#[cfg(target_arch = "wasm32")]
mod imp {
    use std::time::Duration;

    use super::MaximaError;

    pub(super) struct Inner;

    impl Inner {
        pub(super) fn new(_executable: String, _timeout: Duration) -> Self {
            Self
        }

        pub(super) fn start(&self) -> Result<String, MaximaError> {
            Err(MaximaError::not_available("Maxima needs the desktop app"))
        }

        pub(super) fn version(&self) -> Option<String> {
            None
        }

        pub(super) fn is_running(&self) -> bool {
            false
        }

        pub(super) fn batch(
            &self,
            _prelude: &[String],
            _defs: &[String],
            _cmd: &str,
            _questions: super::SignQuestions,
        ) -> Result<String, MaximaError> {
            Err(MaximaError::not_available("Maxima needs the desktop app"))
        }

        pub(super) fn script(&self, _prelude: &[String], _defs: &[String], _body: &str) -> Result<String, MaximaError> {
            Err(MaximaError::not_available("Maxima needs the desktop app"))
        }

        pub(super) fn reset(&self) {}

        pub(super) fn cancel(&self) {}
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod imp {
    use std::io::{Read, Write};
    use std::process::{Child, ChildStdin, Command, Stdio};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, SyncSender, channel, sync_channel};
    use std::sync::{Mutex, MutexGuard};
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, Instant};

    #[cfg(unix)]
    use super::MAXIMA_MEMORY_LIMIT_KIB;
    use super::{
        MAXIMA_DRAIN_GRACE, MAXIMA_STDERR_BYTES, MAXIMA_STDOUT_BYTES, MaximaError, SignQuestions, brackets_balanced, maxima_error,
        maxima_error_message, parse_maxima_version,
    };

    /// How long to wait for late stderr bytes after an error marker. Maxima
    /// writes the error before the marker, so this is normally instant.
    const STDERR_GRACE: Duration = Duration::from_millis(25);
    /// Cancellation is checked at least this often while waiting for output.
    const CANCEL_POLL: Duration = Duration::from_millis(20);
    /// Continuation lines allowed for one wrapped value.
    const OUTPUT_LINE_LIMIT: usize = 4000;
    const EVENT_CHUNK: usize = 8 * 1024;
    /// Bounded queue between the pipe readers and the request thread.
    const EVENT_QUEUE: usize = 64;
    /// Answer lines queued after a solver command, alternating `zero$` and
    /// `pos$`. Maxima reads the next input line as its answer when it asks a
    /// sign question; any line not used as an answer is a suppressed no-op.
    const SIGN_ANSWER_LINES: usize = 8;
    /// Lines allowed for one question prompt; Maxima wraps a long prompt
    /// onto indented continuation lines.
    const QUESTION_MAX_LINES: usize = 8;

    pub(super) struct Inner {
        executable: String,
        timeout: Duration,
        state: Mutex<ServiceState>,
        cancel_epoch: AtomicU64,
    }

    struct ServiceState {
        process: Option<Running>,
        next_id: u64,
        version: Option<String>,
    }

    #[derive(Clone, Default, PartialEq, Eq)]
    struct Loaded {
        prelude: Vec<String>,
        defs: Vec<String>,
    }

    struct Running {
        child: Child,
        input: Option<Sender<Vec<u8>>>,
        events: Option<Receiver<StreamEvent>>,
        readers: Vec<JoinHandle<()>>,
        writer: Option<JoinHandle<()>>,
        initialized: bool,
        loaded: Loaded,
    }

    enum StreamEvent {
        Out(Vec<u8>),
        Err(Vec<u8>),
        OutClosed,
        ErrClosed,
    }

    #[derive(Clone, Copy)]
    enum RequestKind<'a> {
        Batch(&'a str),
        Script(&'a str),
    }

    enum AttemptError {
        /// Maxima answered with an error but the process is still usable.
        Reject(MaximaError),
        /// A cleanup already happened and the request may run once more.
        Died(MaximaError),
        /// A cleanup already happened and the error is final.
        Fatal(MaximaError),
    }

    enum Response {
        Ok(String),
        Reject(MaximaError),
        Dead(MaximaError),
        Fatal(MaximaError),
    }

    enum Parsed {
        NeedMore,
        Done(String),
        OutputTooLarge,
    }

    impl Inner {
        pub(super) fn new(executable: String, timeout: Duration) -> Self {
            Self {
                executable,
                timeout,
                state: Mutex::new(ServiceState { process: None, next_id: 1, version: None }),
                cancel_epoch: AtomicU64::new(0),
            }
        }

        pub(super) fn start(&self) -> Result<String, MaximaError> {
            let mut state = lock_state(&self.state);
            self.ensure_started(&mut state)?;
            state.version.clone().ok_or_else(|| MaximaError::process("Maxima gave no version"))
        }

        pub(super) fn version(&self) -> Option<String> {
            lock_state(&self.state).version.clone()
        }

        pub(super) fn is_running(&self) -> bool {
            let mut state = lock_state(&self.state);
            let alive = match state.process.as_mut() {
                Some(running) => matches!(running.child.try_wait(), Ok(None)),
                None => false,
            };
            if !alive {
                state.process = None;
            }
            alive
        }

        pub(super) fn batch(&self, prelude: &[String], defs: &[String], cmd: &str, questions: SignQuestions) -> Result<String, MaximaError> {
            self.request(prelude, defs, RequestKind::Batch(cmd), questions)
        }

        pub(super) fn script(&self, prelude: &[String], defs: &[String], body: &str) -> Result<String, MaximaError> {
            self.request(prelude, defs, RequestKind::Script(body), SignQuestions::Refuse)
        }

        pub(super) fn reset(&self) {
            // Wake an in-flight request so reset never waits a full timeout.
            self.cancel();
            let mut state = lock_state(&self.state);
            state.process = None;
            state.version = None;
        }

        pub(super) fn cancel(&self) {
            self.cancel_epoch.fetch_add(1, Ordering::SeqCst);
        }

        fn ensure_started(&self, state: &mut ServiceState) -> Result<(), MaximaError> {
            let alive = match state.process.as_mut() {
                Some(running) => matches!(running.child.try_wait(), Ok(None)),
                None => false,
            };
            if alive {
                return Ok(());
            }
            if state.process.is_some() {
                state.process = None;
            }
            state.version = None;
            let version = probe_version(&self.executable, self.timeout)?;
            let running = spawn_process(&self.executable)?;
            state.version = Some(version);
            state.process = Some(running);
            Ok(())
        }

        fn request(&self, prelude: &[String], defs: &[String], kind: RequestKind<'_>, questions: SignQuestions) -> Result<String, MaximaError> {
            let mut state = lock_state(&self.state);
            let mut retried = false;
            loop {
                match self.attempt(&mut state, prelude, defs, kind, questions) {
                    Ok(value) => return Ok(value),
                    Err(AttemptError::Reject(msg)) | Err(AttemptError::Fatal(msg)) => return Err(msg),
                    Err(AttemptError::Died(msg)) => {
                        if retried {
                            return Err(msg);
                        }
                        retried = true;
                    }
                }
            }
        }

        fn attempt(
            &self,
            state: &mut ServiceState,
            prelude: &[String],
            defs: &[String],
            kind: RequestKind<'_>,
            questions: SignQuestions,
        ) -> Result<String, AttemptError> {
            self.ensure_started(state).map_err(AttemptError::Fatal)?;
            let needs_reset = match state.process.as_ref() {
                Some(running) => running.initialized && (running.loaded.prelude != prelude || !defs.starts_with(&running.loaded.defs)),
                None => return Err(AttemptError::Died(MaximaError::process("Maxima failed"))),
            };
            if needs_reset {
                state.process = None;
                self.ensure_started(state).map_err(AttemptError::Fatal)?;
            }
            let id = state.next_id;
            state.next_id = state.next_id.checked_add(1).unwrap_or(1);
            let sentinel = format!("MC_UNSET_{id}");
            let (initialized, loaded_defs) = match state.process.as_ref() {
                Some(running) => (running.initialized, running.loaded.defs.clone()),
                None => return Err(AttemptError::Died(MaximaError::process("Maxima failed"))),
            };
            let script = build_script(prelude, defs, kind, id, initialized, &loaded_defs, &sentinel, questions);
            let Some(running) = state.process.as_mut() else {
                return Err(AttemptError::Died(MaximaError::process("Maxima failed")));
            };
            // Load the epoch before sending so a cancel after this point is seen.
            let cancel_epoch = self.cancel_epoch.load(Ordering::SeqCst);
            let sent = running.input.as_ref().is_some_and(|input| input.send(script.into_bytes()).is_ok());
            if !sent {
                state.process = None;
                return Err(AttemptError::Died(MaximaError::process("Maxima failed")));
            }
            let deadline = Instant::now() + self.timeout;
            let response = wait_response(running, id, kind, &sentinel, deadline, self.timeout, &self.cancel_epoch, cancel_epoch, questions);
            match response {
                Response::Ok(value) => {
                    // Only a successful response proves the prelude and definitions loaded.
                    running.initialized = true;
                    running.loaded = Loaded { prelude: prelude.to_vec(), defs: defs.to_vec() };
                    Ok(value)
                }
                Response::Reject(msg) => Err(AttemptError::Reject(msg)),
                Response::Dead(msg) => {
                    state.process = None;
                    Err(AttemptError::Died(msg))
                }
                Response::Fatal(msg) => {
                    state.process = None;
                    Err(AttemptError::Fatal(msg))
                }
            }
        }
    }

    impl Drop for Running {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
            self.input.take();
            self.events.take();
            let deadline = Instant::now() + MAXIMA_DRAIN_GRACE;
            if let Some(writer) = self.writer.take() {
                join_bounded(writer, deadline);
            }
            for reader in self.readers.drain(..) {
                join_bounded(reader, deadline);
            }
        }
    }

    fn lock_state(state: &Mutex<ServiceState>) -> MutexGuard<'_, ServiceState> {
        match state.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    const VERSION_OUTPUT_BYTES: usize = 64 * 1024;

    fn probe_version(executable: &str, timeout: Duration) -> Result<String, MaximaError> {
        let mut command = maxima_command(executable);
        command.arg("--version").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = command.spawn().map_err(|error| {
            MaximaError::not_available(format!("cannot start Maxima ({executable} missing? install it, e.g. `sudo pacman -S maxima`): {error}"))
        })?;
        let Some(stdout) = child.stdout.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(MaximaError::process("Maxima failed"));
        };
        let Some(stderr) = child.stderr.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(MaximaError::process("Maxima failed"));
        };
        let (tx, rx) = channel::<(bool, Vec<u8>)>();
        let out_tx = tx.clone();
        let out_reader = match thread::Builder::new().name("maxima-version-out".to_string()).spawn(move || probe_reader(stdout, false, out_tx)) {
            Ok(handle) => handle,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(MaximaError::process(format!("could not start Maxima version reader: {error}")));
            }
        };
        let err_reader = match thread::Builder::new().name("maxima-version-err".to_string()).spawn(move || probe_reader(stderr, true, tx)) {
            Ok(handle) => handle,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                join_bounded(out_reader, Instant::now() + MAXIMA_DRAIN_GRACE);
                return Err(MaximaError::process(format!("could not start Maxima version reader: {error}")));
            }
        };
        let deadline = Instant::now() + timeout;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => {
                    if Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(MaximaError::timeout(format!(
                            "Maxima version check did not answer within {}; install a working Maxima",
                            format_seconds(timeout)
                        )));
                    }
                    thread::sleep(Duration::from_millis(10));
                }
                Err(error) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(MaximaError::process(format!("Maxima version check failed: {error}")));
                }
            }
        };
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        for _ in 0..2 {
            // The child exited; allow only a short flush for a possible inherited pipe.
            match rx.recv_timeout(Duration::from_millis(200)) {
                Ok((false, bytes)) => stdout = bytes,
                Ok((true, bytes)) => stderr = bytes,
                Err(_) => break,
            }
        }
        drop(rx);
        join_bounded(out_reader, Instant::now() + Duration::from_millis(200));
        join_bounded(err_reader, Instant::now() + Duration::from_millis(200));
        if status.success() {
            let text = format!("{}\n{}", String::from_utf8_lossy(&stdout), String::from_utf8_lossy(&stderr));
            parse_maxima_version(&text).ok_or_else(|| MaximaError::process("Maxima was found but did not report its version (exit 0)"))
        } else if matches!(status.code(), Some(126) | Some(127)) {
            Err(MaximaError::not_available(format!(
                "cannot start Maxima ({executable} missing or not executable; install Maxima and add it to PATH): exit {}",
                status.code().unwrap_or(-1)
            )))
        } else {
            Err(MaximaError::process(format!("Maxima was found but did not report its version (exit {})", status.code().unwrap_or(-1))))
        }
    }

    fn probe_reader<R: Read>(mut pipe: R, is_err: bool, tx: Sender<(bool, Vec<u8>)>) {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        while buf.len() < VERSION_OUTPUT_BYTES {
            let max = (VERSION_OUTPUT_BYTES - buf.len()).min(chunk.len());
            match pipe.read(&mut chunk[..max]) {
                Ok(0) => break,
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        let _ = tx.send((is_err, buf));
    }

    fn maxima_command(executable: &str) -> Command {
        #[cfg(unix)]
        {
            let mut command = Command::new("sh");
            command.arg("-c").arg(format!("ulimit -v {MAXIMA_MEMORY_LIMIT_KIB} 2>/dev/null || true; exec \"$0\" \"$@\"")).arg(executable);
            command
        }
        #[cfg(not(unix))]
        {
            Command::new(executable)
        }
    }

    fn spawn_process(executable: &str) -> Result<Running, MaximaError> {
        let mut command = maxima_command(executable);
        command.arg("--very-quiet").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = command.spawn().map_err(|error| {
            MaximaError::not_available(format!("cannot start Maxima ({executable} missing? install it, e.g. `sudo pacman -S maxima`): {error}"))
        })?;
        let Some(stdin) = child.stdin.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(MaximaError::process("Maxima failed"));
        };
        let Some(stdout) = child.stdout.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(MaximaError::process("Maxima failed"));
        };
        let Some(stderr) = child.stderr.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(MaximaError::process("Maxima failed"));
        };
        let (input_tx, input_rx) = channel::<Vec<u8>>();
        let (event_tx, event_rx) = sync_channel::<StreamEvent>(EVENT_QUEUE);
        let writer = match thread::Builder::new().name("maxima-writer".to_string()).spawn(move || writer_loop(stdin, input_rx)) {
            Ok(handle) => handle,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                drop(event_tx);
                drop(event_rx);
                drop(input_tx);
                return Err(MaximaError::process(format!("could not start Maxima writer: {error}")));
            }
        };
        let out_reader = match thread::Builder::new().name("maxima-stdout".to_string()).spawn({
            let tx = event_tx.clone();
            move || reader_loop(stdout, false, tx)
        }) {
            Ok(handle) => handle,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                drop(event_tx);
                drop(event_rx);
                drop(input_tx);
                join_bounded(writer, Instant::now() + MAXIMA_DRAIN_GRACE);
                return Err(MaximaError::process(format!("could not start Maxima reader: {error}")));
            }
        };
        let err_reader = match thread::Builder::new().name("maxima-stderr".to_string()).spawn({
            let tx = event_tx.clone();
            move || reader_loop(stderr, true, tx)
        }) {
            Ok(handle) => handle,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                drop(event_tx);
                drop(event_rx);
                drop(input_tx);
                let deadline = Instant::now() + MAXIMA_DRAIN_GRACE;
                join_bounded(writer, deadline);
                join_bounded(out_reader, deadline);
                return Err(MaximaError::process(format!("could not start Maxima reader: {error}")));
            }
        };
        drop(event_tx);
        Ok(Running {
            child,
            input: Some(input_tx),
            events: Some(event_rx),
            readers: vec![out_reader, err_reader],
            writer: Some(writer),
            initialized: false,
            loaded: Loaded::default(),
        })
    }

    fn writer_loop(mut stdin: ChildStdin, input: Receiver<Vec<u8>>) {
        let mut buf = Vec::new();
        while let Ok(data) = input.recv() {
            buf.clear();
            buf.extend_from_slice(&data);
            if stdin.write_all(&buf).is_err() {
                return;
            }
            if stdin.flush().is_err() {
                return;
            }
        }
    }

    fn reader_loop<R: Read>(mut pipe: R, is_err: bool, tx: SyncSender<StreamEvent>) {
        let mut buf = [0u8; EVENT_CHUNK];
        loop {
            match pipe.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    let chunk = buf[..n].to_vec();
                    let event = if is_err { StreamEvent::Err(chunk) } else { StreamEvent::Out(chunk) };
                    if tx.send(event).is_err() {
                        return;
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        let closed = if is_err { StreamEvent::ErrClosed } else { StreamEvent::OutClosed };
        let _ = tx.send(closed);
    }

    fn join_bounded(handle: JoinHandle<()>, deadline: Instant) {
        while !handle.is_finished() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        if handle.is_finished() {
            let _ = handle.join();
        }
    }

    fn push_stmt(script: &mut String, stmt: &str) {
        let stmt = stmt.trim().trim_end_matches(';');
        if !stmt.is_empty() {
            script.push_str(stmt);
            script.push_str("$\n");
        }
    }

    fn build_script(
        prelude: &[String],
        defs: &[String],
        kind: RequestKind<'_>,
        id: u64,
        initialized: bool,
        loaded_defs: &[String],
        sentinel: &str,
        questions: SignQuestions,
    ) -> String {
        let mut script = String::new();
        if !initialized {
            script.push_str("linel:10000$display2d:false$ratprint:false$\n");
            for p in prelude {
                push_stmt(&mut script, p);
            }
        }
        let new_defs = if initialized { defs.get(loaded_defs.len()..).unwrap_or(&[]) } else { defs };
        for d in new_defs {
            push_stmt(&mut script, d);
        }
        let marker = format!("MC_END_{id}");
        match kind {
            RequestKind::Batch(cmd) => {
                let cmd = cmd.trim().trim_end_matches(';');
                script.push_str(&format!("MC_RES:{sentinel}$\nMC_RES:({cmd})$"));
                if questions == SignQuestions::AnswerSigns {
                    // Maxima reads the next input line as its answer when a
                    // solver asks a sign question. The queue alternates
                    // `zero$` and `pos$`: the three-way form and the
                    // restricted forms except "positive or negative?" accept
                    // `zero`, while "positive or negative?" rejects it, asks
                    // again and then accepts `pos`. Unused lines are
                    // suppressed statements without side effects.
                    for i in 0..SIGN_ANSWER_LINES {
                        script.push_str(if i % 2 == 0 { "\nzero$" } else { "\npos$" });
                    }
                }
                script.push_str(&format!("\nprint(\"{marker}\",MC_RES)$\n"));
            }
            RequestKind::Script(body) => {
                let begin = format!("MC_BEGIN_{id}");
                let body = body.trim().trim_end_matches([';', '$']);
                script.push_str(&format!("print(\"{begin}\")$\n{body}$\nprint(\"{marker}\")$\n"));
            }
        }
        script
    }

    fn format_seconds(timeout: Duration) -> String {
        if timeout.subsec_nanos() == 0 { format!("{} seconds", timeout.as_secs()) } else { format!("{:.3} seconds", timeout.as_secs_f64()) }
    }

    fn timeout_message(timeout: Duration) -> MaximaError {
        MaximaError::timeout(format!("Maxima did not answer within {}; simplify the expression", format_seconds(timeout)))
    }

    fn process_error(stderr: &[u8]) -> MaximaError {
        if stderr.is_empty() {
            MaximaError::process("Maxima failed")
        } else {
            MaximaError::process(maxima_error_message(&String::from_utf8_lossy(stderr)))
        }
    }

    /// Next complete Maxima question (`Is … ?`) in `stdout` from `scanned`
    /// on. Maxima wraps a long prompt onto indented continuation lines and
    /// follows the prompt with a blank line; the lines are joined into one
    /// question and the blank line is required, so printed text that happens
    /// to start with `Is ` is ordinary output. A partial prompt stays
    /// unscanned until the rest arrives. Ordinary output is skipped for good.
    fn next_question(stdout: &[u8], scanned: &mut usize) -> Option<String> {
        loop {
            let start = *scanned;
            let rest = stdout.get(start..)?;
            let first_newline = rest.iter().position(|byte| *byte == b'\n')?;
            let first = rest[..first_newline].trim_ascii();
            if !first.starts_with(b"Is ") {
                *scanned = start + first_newline + 1;
                continue;
            }
            let mut joined = String::from_utf8_lossy(first).into_owned();
            let mut pos = start + first_newline + 1;
            let mut complete = first.ends_with(b"?");
            let mut lines = 1usize;
            let mut wait = false;
            let mut ordinary = false;
            while !complete && lines < QUESTION_MAX_LINES {
                let Some(rest) = stdout.get(pos..) else {
                    wait = true;
                    break;
                };
                let Some(newline) = rest.iter().position(|byte| *byte == b'\n') else {
                    wait = true;
                    break;
                };
                let raw = &rest[..newline];
                let line = raw.trim_ascii();
                if line.is_empty() {
                    pos += newline + 1;
                    lines += 1;
                    continue;
                }
                // Prompt lines after the first start with indentation.
                if !raw.first().is_some_and(|byte| *byte == b' ' || *byte == b'\t') && !line.ends_with(b"?") {
                    ordinary = true;
                    break;
                }
                joined.push(' ');
                joined.push_str(&String::from_utf8_lossy(line));
                pos += newline + 1;
                lines += 1;
                complete = line.ends_with(b"?");
            }
            if complete {
                // A real prompt ends with a blank line; printed text such as
                // `print("Is 2+2 = 4?")` is followed by ordinary output.
                let Some(rest) = stdout.get(pos..) else {
                    *scanned = start;
                    return None;
                };
                let Some(newline) = rest.iter().position(|byte| *byte == b'\n') else {
                    *scanned = start;
                    return None;
                };
                if rest[..newline].trim_ascii().is_empty() {
                    *scanned = pos + newline + 1;
                    return Some(joined);
                }
                *scanned = start + first_newline + 1;
                continue;
            }
            if wait {
                // Keep the prompt start for the next chunk.
                *scanned = start;
                return None;
            }
            if ordinary || lines >= QUESTION_MAX_LINES {
                // Not a prompt after all: skip its first line only.
                *scanned = start + first_newline + 1;
                continue;
            }
            *scanned = start;
            return None;
        }
    }

    /// The sign questions Maxima's solvers ask before inverting a root:
    /// the three-way "positive, negative or zero?" form and the restricted
    /// "positive or zero?", "negative or zero?", "positive or negative?"
    /// and "zero or nonzero?" forms.
    fn is_sign_question(question: &str) -> bool {
        [" positive, negative or zero?", " positive or zero?", " negative or zero?", " positive or negative?", " zero or nonzero?"]
            .iter()
            .any(|ending| question.ends_with(ending))
    }

    /// Scan the new stdout bytes for Maxima's interactive questions. A sign
    /// question is allowed only when the script queued its answers for it,
    /// and the queue has `SIGN_ANSWER_LINES` lines; one more stops the
    /// request at once. Any other question stops it at once too.
    fn check_questions(stdout: &[u8], scanned: &mut usize, questions: SignQuestions, answered: &mut usize) -> Option<MaximaError> {
        while let Some(question) = next_question(stdout, scanned) {
            if questions == SignQuestions::AnswerSigns && is_sign_question(&question) {
                *answered += 1;
                if *answered <= SIGN_ANSWER_LINES {
                    continue;
                }
                return Some(MaximaError::evaluation("Maxima asked too many questions about this expression; simplify the expression".to_string()));
            }
            let raw = format!("Maxima asked a question: {question}");
            let message = crate::math::result::MathResult::assumption_from_error(&raw).map_or(raw, |a| a.display_da());
            return Some(MaximaError::evaluation(message));
        }
        None
    }

    fn wait_response(
        running: &mut Running,
        id: u64,
        kind: RequestKind<'_>,
        sentinel: &str,
        deadline: Instant,
        timeout: Duration,
        cancel: &AtomicU64,
        cancel_epoch: u64,
        questions: SignQuestions,
    ) -> Response {
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let mut error_seen = false;
        let mut grace_deadline: Option<Instant> = None;
        // stdout can close before the stderr reader has delivered the child's
        // last message; give stderr a short grace before reporting the death.
        let mut stdout_closed = false;
        let mut close_grace: Option<Instant> = None;
        let mut scanned = 0usize;
        let mut answered = 0usize;
        loop {
            if cancel.load(Ordering::SeqCst) != cancel_epoch {
                return Response::Fatal(MaximaError::cancelled("Maxima was cancelled"));
            }
            match parse_response(&stdout, id, kind) {
                Parsed::OutputTooLarge => return Response::Fatal(MaximaError::output_too_large("Maxima output too large")),
                Parsed::Done(value) => match kind {
                    RequestKind::Batch(_) => {
                        if value == sentinel {
                            error_seen = true;
                            if grace_deadline.is_none() {
                                grace_deadline = Some(Instant::now() + STDERR_GRACE);
                            }
                        } else if value.is_empty() {
                            return Response::Reject(MaximaError::evaluation("Maxima produced an empty result"));
                        } else {
                            return Response::Ok(value);
                        }
                    }
                    RequestKind::Script(_) => return Response::Ok(value),
                },
                Parsed::NeedMore => {}
            }
            if error_seen
                && let Some(limit) = grace_deadline
                && Instant::now() >= limit
            {
                return Response::Reject(maxima_error(&String::from_utf8_lossy(&stderr)));
            }
            if stdout_closed
                && let Some(limit) = close_grace
                && Instant::now() >= limit
            {
                return Response::Dead(process_error(&stderr));
            }
            let now = Instant::now();
            if now >= deadline {
                return Response::Fatal(timeout_message(timeout));
            }
            let mut wait = deadline.saturating_duration_since(now).min(CANCEL_POLL);
            if let Some(limit) = grace_deadline {
                wait = wait.min(limit.saturating_duration_since(now));
            }
            if let Some(limit) = close_grace {
                wait = wait.min(limit.saturating_duration_since(now));
            }
            let Some(events) = running.events.as_ref() else {
                return Response::Dead(MaximaError::process("Maxima failed"));
            };
            match events.recv_timeout(wait) {
                Ok(StreamEvent::Out(chunk)) => {
                    if stdout.len().saturating_add(chunk.len()) > MAXIMA_STDOUT_BYTES {
                        return Response::Fatal(MaximaError::output_too_large("Maxima produced too much output; simplify the expression"));
                    }
                    if !error_seen {
                        stdout.extend_from_slice(&chunk);
                        // Maxima is waiting for an answer to a question; it
                        // cannot print the end marker until it gets one.
                        if let Some(error) = check_questions(&stdout, &mut scanned, questions, &mut answered) {
                            return Response::Fatal(error);
                        }
                    }
                }
                Ok(StreamEvent::Err(chunk)) => {
                    if stderr.len().saturating_add(chunk.len()) > MAXIMA_STDERR_BYTES {
                        return Response::Fatal(MaximaError::output_too_large("Maxima produced too much output; simplify the expression"));
                    }
                    stderr.extend_from_slice(&chunk);
                }
                Ok(StreamEvent::OutClosed) => {
                    if error_seen {
                        return Response::Fatal(maxima_error(&String::from_utf8_lossy(&stderr)));
                    }
                    stdout_closed = true;
                    if close_grace.is_none() {
                        close_grace = Some(Instant::now() + STDERR_GRACE);
                    }
                }
                Ok(StreamEvent::ErrClosed) => {
                    if stdout_closed {
                        if error_seen {
                            return Response::Fatal(maxima_error(&String::from_utf8_lossy(&stderr)));
                        }
                        return Response::Dead(process_error(&stderr));
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    if error_seen {
                        return Response::Fatal(maxima_error(&String::from_utf8_lossy(&stderr)));
                    }
                    return Response::Dead(process_error(&stderr));
                }
            }
        }
    }

    fn parse_response(bytes: &[u8], id: u64, kind: RequestKind<'_>) -> Parsed {
        let Some(last_nl) = bytes.iter().rposition(|b| *b == b'\n') else {
            return Parsed::NeedMore;
        };
        let text = String::from_utf8_lossy(&bytes[..=last_nl]);
        let lines: Vec<&str> = text.lines().collect();
        match kind {
            RequestKind::Batch(_) => {
                let marker = format!("MC_END_{id}");
                let mut found = None;
                for (i, line) in lines.iter().enumerate() {
                    let trimmed = line.trim();
                    if let Some(rest) = trimmed.strip_prefix(&marker)
                        && (rest.is_empty() || rest.starts_with(char::is_whitespace))
                    {
                        found = Some((i, rest.trim().to_string()));
                        break;
                    }
                }
                let Some((index, mut full)) = found else {
                    return Parsed::NeedMore;
                };
                if full.is_empty() {
                    return Parsed::Done(full);
                }
                let following = &lines[index + 1..];
                let mut consumed = 0usize;
                loop {
                    if brackets_balanced(&full) {
                        return Parsed::Done(full);
                    }
                    let Some(line) = following.get(consumed) else {
                        return Parsed::NeedMore;
                    };
                    if consumed >= OUTPUT_LINE_LIMIT {
                        return Parsed::OutputTooLarge;
                    }
                    full.push_str(line.trim());
                    consumed += 1;
                }
            }
            RequestKind::Script(_) => {
                let begin = format!("MC_BEGIN_{id}");
                let end = format!("MC_END_{id}");
                let Some(start) = lines.iter().position(|line| line.trim() == begin) else {
                    return Parsed::NeedMore;
                };
                let mut output = Vec::new();
                for line in &lines[start + 1..] {
                    if line.trim() == end {
                        return Parsed::Done(output.join("\n"));
                    }
                    output.push(*line);
                }
                Parsed::NeedMore
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn done(parsed: Parsed) -> String {
            match parsed {
                Parsed::Done(value) => value,
                Parsed::NeedMore => panic!("expected a complete value"),
                Parsed::OutputTooLarge => panic!("unexpected output too large"),
            }
        }

        #[test]
        fn parser_matches_only_the_exact_request_id() {
            let bytes = b"MC_END_12 5\nMC_END_1 7\n";
            assert_eq!(done(parse_response(bytes, 1, RequestKind::Batch("x"))), "7");
            assert!(matches!(parse_response(b"MC_END_12 5\n", 1, RequestKind::Batch("x")), Parsed::NeedMore));
        }

        #[test]
        fn parser_joins_wrapped_values() {
            let bytes = b"MC_END_3 [[1,\n2]]\n[[1,2]]\n";
            assert_eq!(done(parse_response(bytes, 3, RequestKind::Batch("x"))), "[[1,2]]");
        }

        #[test]
        fn script_parser_returns_lines_between_markers() {
            let bytes = b"noise\nMC_BEGIN_4 \n$$x^2$$\nMC_END_4 \n";
            assert_eq!(done(parse_response(bytes, 4, RequestKind::Script("tex(x^2)"))), "$$x^2$$");
        }

        #[test]
        fn question_lines_are_found_once_and_only_sign_questions_are_answered() {
            let mut scanned = 0;
            let out = b";;; Loading\nIs 2*a*x+b positive, negative or zero?\n\nmore\n";
            assert_eq!(next_question(out, &mut scanned).as_deref(), Some("Is 2*a*x+b positive, negative or zero?"));
            assert_eq!(next_question(out, &mut scanned), None);
            assert!(is_sign_question("Is 2*a*x+b positive, negative or zero?"));
            assert!(is_sign_question("Is y positive or zero?"));
            assert!(is_sign_question("Is a positive or negative?"));
            assert!(is_sign_question("Is t negative or zero?"));
            assert!(is_sign_question("Is x + 1 zero or nonzero?"));
            assert!(!is_sign_question("Is x an integer?"));
            let mut partial = 0;
            assert_eq!(next_question(b"Is y positive, neg", &mut partial), None);
            let mut printed = 0;
            assert_eq!(next_question(b"Is 2+2 = 4? \nMC_END_1 4\n", &mut printed), None, "printed text is not a prompt");
            let mut waiting = 0;
            assert_eq!(next_question(b"Is a positive or negative?\n", &mut waiting), None, "a prompt needs its blank line");
            assert_eq!(next_question(b"Is a positive or negative?\n\n", &mut waiting).as_deref(), Some("Is a positive or negative?"));
        }

        #[cfg(unix)]
        #[test]
        fn wrapped_question_stops_at_once_or_gets_its_queued_answer() {
            let fake = crate::maxima::test_support::FakeMaxima::new("askwrap");
            let service = fake.service(Duration::from_secs(5));
            let started = std::time::Instant::now();
            let err = service.batch(&[], &[], "ASKWRAP").unwrap_err();
            assert!(err.message().contains("Antagelse nødvendig: Is 2*a*x+b positive, negative or zero?"), "{err}");
            assert!(started.elapsed() < Duration::from_secs(2), "refusing a wrapped prompt took {:?}", started.elapsed());
            let started = std::time::Instant::now();
            let err = service.batch_with_questions(&[], &[], "ASKODD", SignQuestions::AnswerSigns).unwrap_err();
            assert!(err.message().contains("Is xxxx") && err.message().contains("an integer?"), "{err}");
            assert!(started.elapsed() < Duration::from_secs(2), "refusing a wrapped integer question took {:?}", started.elapsed());
            assert_eq!(service.batch_with_questions(&[], &[], "ASKWRAP", SignQuestions::AnswerSigns).expect("answered wrapped sign question"), "4");
        }

        #[test]
        fn wrapped_prompts_are_joined_and_capped_by_the_answer_queue() {
            let full = b"noise\nIs 2*a*x+b\n    positive, negative or zero?\n\nIs x an integer?\n\n";
            let mut scanned = 0;
            assert_eq!(next_question(&full[..24], &mut scanned), None, "a partial prompt waits for the rest");
            assert_eq!(scanned, 6, "the prompt start stays unscanned");
            assert_eq!(next_question(full, &mut scanned).as_deref(), Some("Is 2*a*x+b positive, negative or zero?"));
            assert_eq!(next_question(full, &mut scanned).as_deref(), Some("Is x an integer?"));
            assert_eq!(next_question(full, &mut scanned), None);
            let mut scanned = 0;
            assert_eq!(next_question(b"Is this plain text\nnext\nIs x an integer?\n\n", &mut scanned).as_deref(), Some("Is x an integer?"));

            let mut scanned = 0;
            let mut answered = 0;
            let mut output = Vec::new();
            for i in 0..=SIGN_ANSWER_LINES {
                output.extend_from_slice(format!("Is x{i} positive or zero?\n\n").as_bytes());
            }
            assert_eq!(
                check_questions(&output[..output.len() - 20], &mut scanned, SignQuestions::AnswerSigns, &mut answered),
                None,
                "a partial question is not counted"
            );
            let err =
                check_questions(&output, &mut scanned, SignQuestions::AnswerSigns, &mut answered).expect("one question more than queued answers");
            assert!(err.message().contains("too many questions"), "{err}");
            assert_eq!(answered, SIGN_ANSWER_LINES + 1);
        }

        #[test]
        fn error_text_keeps_error_lines_and_drops_the_ecl_hint() {
            let text = super::super::maxima_error_message("  first line\n\nsecond line\n-- an error. To debug this try: debugmode(true);\n");
            assert_eq!(text, "Maxima error: first line; second line");
            assert_eq!(super::super::maxima_error_message("  \n"), "Maxima gave no result");
        }

        #[test]
        fn process_error_with_stderr_keeps_process_kind() {
            let err = process_error(b"boom\n");
            assert_eq!(err.kind(), crate::MaximaErrorKind::Process);
            assert!(err.message().contains("Maxima error: boom"), "{err}");
        }

        #[test]
        fn brackets_reject_mismatched_types_and_ignore_strings() {
            assert!(brackets_balanced("[x = 1]"));
            assert!(brackets_balanced("42"));
            assert!(brackets_balanced("[\"a[b\"]"));
            assert!(!brackets_balanced("([)]"));
            assert!(!brackets_balanced("[[1,2]"));
            assert!(!brackets_balanced(""));
        }
    }
}

#[cfg(test)]
#[cfg(unix)]
pub(crate) mod test_support {
    use std::time::Duration;

    use super::MaximaService;

    /// Small scripted Maxima executable for service and command tests.
    pub(crate) struct FakeMaxima {
        dir: std::path::PathBuf,
        executable: String,
    }

    #[derive(Clone, Copy)]
    enum FakeBehavior {
        Normal,
        HangVersion,
        Hanging,
        Flooding,
        Failing,
        Crashing,
    }

    impl FakeMaxima {
        pub(crate) fn new(name: &str) -> Self {
            Self::create(name, FakeBehavior::Normal)
        }

        pub(crate) fn with_hanging_version(name: &str) -> Self {
            Self::create(name, FakeBehavior::HangVersion)
        }

        /// Hangs on its first batch request.
        pub(crate) fn hanging(name: &str) -> Self {
            Self::create(name, FakeBehavior::Hanging)
        }

        /// Floods stdout on its first batch request.
        pub(crate) fn flooding(name: &str) -> Self {
            Self::create(name, FakeBehavior::Flooding)
        }

        /// Reports an evaluation failure on its first batch request.
        pub(crate) fn failing(name: &str) -> Self {
            Self::create(name, FakeBehavior::Failing)
        }

        /// Exits before reading its first batch request.
        pub(crate) fn crashing(name: &str) -> Self {
            Self::create(name, FakeBehavior::Crashing)
        }

        pub(crate) fn service(&self, timeout: Duration) -> MaximaService {
            MaximaService::with_timeout(&self.executable, timeout)
        }

        fn create(name: &str, behavior: FakeBehavior) -> Self {
            use std::os::unix::fs::PermissionsExt;
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
            let dir = std::env::temp_dir().join(format!(
                "wordcraft-maxima-{name}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("create fake Maxima directory: {e}"));
            let counts = dir.join("starts");
            let loads = dir.join("loads");
            let started = dir.join("started");
            let crashed = dir.join("crashed");
            let hang_version = matches!(behavior, FakeBehavior::HangVersion);
            let initial_hang = if matches!(behavior, FakeBehavior::Hanging) { 1 } else { 0 };
            let initial_flood = if matches!(behavior, FakeBehavior::Flooding) { 1 } else { 0 };
            let initial_fail = if matches!(behavior, FakeBehavior::Failing) { 1 } else { 0 };
            let always_crash = matches!(behavior, FakeBehavior::Crashing);
            let version_command = if hang_version { "while :; do :; done" } else { "echo \"Maxima 5.50.0\"; exit 0" };
            let crash_start = if always_crash { "echo 'fake Maxima crashed' >&2; exit 1" } else { ":" };
            let script = r#"#!/bin/sh
if [ "$1" = "--version" ]; then @VERSION@; fi
echo start >> @COUNTS@
@CRASH_START@
hang=@HANG@
crash=0
flood=@FLOOD@
fail=@FAIL@
ask=0
wrap=0
odd=0
two=0
reply=4
while IFS= read -r line; do
  case "$line" in
    *HANG*) hang=1 ;;
    *CRASH_ONCE*) crash=1 ;;
    *FLOOD*) flood=1 ;;
    *FAIL*) fail=1 ;;
    *ASKWRAP*) ask=1; wrap=1 ;;
    *ASKODD*) ask=1; odd=1 ;;
    *ASK2*) ask=1; two=1 ;;
    *ASK*) ask=1 ;;
    *PRELOAD*) echo load >> @LOADS@ ;;
    *FIRST*) reply=FIRST ;;
    *SECOND*) reply=SECOND ;;
  esac
  case "$line" in
    *'MC_RES:('*)
      if [ "$ask" = 1 ]; then
        ask=0
        if [ "$odd" = 1 ]; then
          odd=0; printf 'Is xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\n    an integer?\n\n'
        elif [ "$two" = 1 ]; then
          two=0; printf 'Is a positive or negative?\n\n'
          IFS= read -r answer
          if [ "$answer" = "zero$" ]; then
            printf 'Is a positive or negative?\n\n'
            IFS= read -r answer
          fi
          if [ "$answer" != "pos$" ]; then
            printf 'unexpected answer: %s\n' "$answer" >&2
            exit 2
          fi
        else
          if [ "$wrap" = 1 ]; then
            wrap=0; printf 'Is 2*a*x+b\n    positive, negative or zero?\n\n'
          else
            printf 'Is 2*a*x+b positive, negative or zero?\n\n'
          fi
          IFS= read -r answer
          if [ "$answer" != "zero$" ]; then
            printf 'unexpected answer: %s\n' "$answer" >&2
            exit 2
          fi
        fi
      fi
    ;;
  esac
  case "$line" in
    *'print("MC_END_'*)
      if [ "$flood" = 1 ]; then big=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa; while [ ${#big} -lt 4000 ]; do big=$big$big; done; while :; do printf '%s\\n' "$big"; done; fi
      id=$(printf '%s\n' "$line" | sed -n 's/.*MC_END_\([0-9][0-9]*\).*/\1/p')
      if [ "$fail" = 1 ]; then printf 'MC_END_%s MC_UNSET_%s\n' "$id" "$id"; hang=0; crash=0; flood=0; fail=0; reply=4; continue; fi
      if [ "$hang" = 1 ]; then : > @STARTED@; read dummy; fi
      if [ "$crash" = 1 ] && [ ! -f @CRASHED@ ]; then : > @CRASHED@; kill -9 $$; fi
      printf 'MC_END_%s %s\n' "$id" "$reply"
      hang=0
      crash=0
      flood=0
      fail=0
      reply=4
    ;;
  esac
done
"#
            .replace("@VERSION@", version_command)
            .replace("@CRASH_START@", crash_start)
            .replace("@HANG@", &initial_hang.to_string())
            .replace("@FLOOD@", &initial_flood.to_string())
            .replace("@FAIL@", &initial_fail.to_string())
            .replace("@COUNTS@", &sh_quote(&counts))
            .replace("@LOADS@", &sh_quote(&loads))
            .replace("@STARTED@", &sh_quote(&started))
            .replace("@CRASHED@", &sh_quote(&crashed));
            let path = dir.join("maxima");
            std::fs::write(&path, script).unwrap_or_else(|e| panic!("write fake Maxima: {e}"));
            let mut perms = std::fs::metadata(&path).unwrap_or_else(|e| panic!("stat fake Maxima: {e}")).permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&path, perms).unwrap_or_else(|e| panic!("chmod fake Maxima: {e}"));
            Self { dir, executable: path.to_string_lossy().into_owned() }
        }

        pub(crate) fn starts(&self) -> usize {
            std::fs::read_to_string(self.dir.join("starts")).map(|text| text.lines().count()).unwrap_or(0)
        }

        pub(crate) fn loads(&self) -> usize {
            std::fs::read_to_string(self.dir.join("loads")).map(|text| text.lines().count()).unwrap_or(0)
        }

        pub(crate) fn started_path(&self) -> std::path::PathBuf {
            self.dir.join("started")
        }
    }

    impl Drop for FakeMaxima {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn sh_quote(path: &std::path::Path) -> String {
        format!("'{}'", path.to_string_lossy().replace('\'', "'\\''"))
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::FakeMaxima;
    use super::*;

    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn missing_executable_is_a_clear_error() {
        let service = MaximaService::with_executable("/nonexistent/wordcraft-maxima-test");
        let err = service.batch(&[], &[], "2+2").unwrap_err();
        assert_eq!(err.kind(), MaximaErrorKind::NotAvailable);
        assert!(err.message().contains("cannot start Maxima"), "{err}");
        assert!(!service.is_running());
    }

    #[cfg(unix)]
    #[test]
    fn version_check_is_bounded_by_timeout() {
        let fake = FakeMaxima::with_hanging_version("version-hang");
        let service = fake.service(Duration::from_millis(200));
        let started = std::time::Instant::now();
        let err = service.start().unwrap_err();
        assert_eq!(err.kind(), MaximaErrorKind::Timeout);
        assert!(err.message().contains("version check") && err.message().contains("0.200 seconds"), "{err}");
        assert!(started.elapsed() < Duration::from_secs(2), "version probe took {:?}", started.elapsed());
        assert!(!service.is_running());
        assert_eq!(fake.starts(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn sign_question_is_answered_only_when_allowed() {
        let fake = FakeMaxima::new("ask");
        let service = fake.service(Duration::from_secs(5));
        let started = std::time::Instant::now();
        let err = service.batch(&[], &[], "ASK").unwrap_err();
        assert!(err.message().contains("Is 2*a*x+b positive, negative or zero?"), "{err}");
        assert!(started.elapsed() < Duration::from_secs(2), "refusing took {:?}", started.elapsed());
        assert!(!service.is_running(), "a refused question stops the waiting process");
        assert_eq!(service.batch_with_questions(&[], &[], "ASK", SignQuestions::AnswerSigns).expect("answered question"), "4");
        assert_eq!(fake.starts(), 2);
        assert_eq!(service.batch(&[], &[], "2+2").expect("batch after answer"), "4");
    }

    #[cfg(unix)]
    #[test]
    fn two_way_sign_question_gets_a_positive_answer() {
        let fake = FakeMaxima::new("ask-two");
        let service = fake.service(Duration::from_secs(5));
        let started = std::time::Instant::now();
        let err = service.batch(&[], &[], "ASK2").unwrap_err();
        assert!(err.message().contains("Is a positive or negative?"), "{err}");
        assert!(started.elapsed() < Duration::from_secs(2), "refusing took {:?}", started.elapsed());
        let answered = service.batch_with_questions(&[], &[], "ASK2", SignQuestions::AnswerSigns).expect("answered two-way sign question");
        assert_eq!(answered, "4");
    }

    #[cfg(unix)]
    #[test]
    fn persistent_process_reuses_unchanged_state() {
        let fake = FakeMaxima::new("reuse");
        let service = fake.service(Duration::from_secs(2));
        assert_eq!(service.batch(&[], &[], "2+2").expect("first batch"), "4");
        assert_eq!(service.batch(&[], &[], "3+3").expect("second batch"), "4");
        assert_eq!(fake.starts(), 1);
        let prelude = vec!["display2d:false".to_string()];
        let defs = vec!["f(x) := x^2".to_string()];
        assert_eq!(service.batch(&prelude, &defs, "f(2)").expect("prelude batch"), "4");
        assert_eq!(service.batch(&prelude, &defs, "f(3)").expect("same state batch"), "4");
        assert_eq!(fake.starts(), 2, "a new prelude starts a fresh process");
        let more_defs = vec!["f(x) := x^2".to_string(), "g(x) := x".to_string()];
        assert_eq!(service.batch(&prelude, &more_defs, "g(2)").expect("appended definition"), "4");
        assert_eq!(fake.starts(), 2, "appended definitions reuse the process");
        assert_eq!(service.batch(&prelude, &[], "2+2").expect("removed definitions"), "4");
        assert_eq!(fake.starts(), 3, "removed definitions reset the process");
        assert_eq!(service.version().as_deref(), Some("5.50.0"));
        assert_eq!(service.start().expect("start reports the version"), "5.50.0");
        assert_eq!(fake.starts(), 3);
    }

    #[cfg(unix)]
    #[test]
    fn crash_restarts_child_and_retries_once() {
        let fake = FakeMaxima::new("crash");
        let service = fake.service(Duration::from_secs(2));
        assert_eq!(service.batch(&[], &[], "CRASH_ONCE").expect("retried batch"), "4");
        assert_eq!(fake.starts(), 2);
        assert!(service.is_running());
    }

    #[cfg(unix)]
    #[test]
    fn reset_stops_the_process_and_clears_state() {
        let fake = FakeMaxima::new("reset");
        let service = fake.service(Duration::from_secs(2));
        assert_eq!(service.batch(&[], &[], "2+2").expect("first batch"), "4");
        assert!(service.is_running());
        service.reset();
        assert!(!service.is_running());
        assert_eq!(service.version(), None);
        assert_eq!(service.batch(&[], &[], "2+2").expect("batch after reset"), "4");
        assert_eq!(fake.starts(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn timeout_kills_child_and_next_request_restarts() {
        let fake = FakeMaxima::new("timeout");
        let service = fake.service(Duration::from_millis(600));
        let started = std::time::Instant::now();
        let err = service.batch(&[], &[], "HANG").unwrap_err();
        assert_eq!(err.kind(), MaximaErrorKind::Timeout);
        assert!(err.message().contains("did not answer"), "{err}");
        assert!(started.elapsed() < Duration::from_secs(2), "timeout took {:?}", started.elapsed());
        assert!(!service.is_running());
        assert_eq!(service.batch(&[], &[], "2+2").expect("batch after timeout"), "4");
        assert_eq!(fake.starts(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn output_flood_kills_child_and_next_request_restarts() {
        let fake = FakeMaxima::new("flood");
        let service = fake.service(Duration::from_secs(5));
        let started = std::time::Instant::now();
        let err = service.batch(&[], &[], "FLOOD").unwrap_err();
        assert_eq!(err.kind(), MaximaErrorKind::OutputTooLarge);
        assert!(err.message().contains("too much output"), "{err}");
        assert!(started.elapsed() < Duration::from_secs(4), "flood took {:?}", started.elapsed());
        assert!(!service.is_running());
        assert_eq!(service.batch(&[], &[], "2+2").expect("batch after flood"), "4");
        assert_eq!(fake.starts(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn cancel_interrupts_an_in_flight_request() {
        use std::sync::Arc;
        let fake = FakeMaxima::new("cancel");
        let started_path = fake.started_path();
        let service = Arc::new(fake.service(Duration::from_secs(5)));
        let worker = Arc::clone(&service);
        let handle = std::thread::spawn(move || worker.batch(&[], &[], "HANG"));
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while !started_path.exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(started_path.exists(), "the fake Maxima did not reach the blocking request");
        let cancelled = std::time::Instant::now();
        service.cancel();
        let err = handle.join().expect("worker thread").unwrap_err();
        assert_eq!(err.kind(), MaximaErrorKind::Cancelled);
        assert!(err.message().contains("cancelled"), "{err}");
        assert!(cancelled.elapsed() < Duration::from_secs(2), "cancel took {:?}", cancelled.elapsed());
        assert!(!service.is_running());
        assert_eq!(service.batch(&[], &[], "2+2").expect("batch after cancel"), "4");
        assert_eq!(fake.starts(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn reset_cancels_an_in_flight_request() {
        use std::sync::Arc;
        let fake = FakeMaxima::new("reset-hang");
        let started_path = fake.started_path();
        let service = Arc::new(fake.service(Duration::from_secs(5)));
        let worker = Arc::clone(&service);
        let handle = std::thread::spawn(move || worker.batch(&[], &[], "HANG"));
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while !started_path.exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(started_path.exists(), "the fake Maxima did not reach the blocking request");
        let reset_started = std::time::Instant::now();
        service.reset();
        assert!(reset_started.elapsed() < Duration::from_secs(2), "reset took {:?}", reset_started.elapsed());
        let err = handle.join().expect("worker thread").unwrap_err();
        assert_eq!(err.kind(), MaximaErrorKind::Cancelled);
        assert!(err.message().contains("cancelled"), "{err}");
        assert!(!service.is_running());
        assert_eq!(service.batch(&[], &[], "2+2").expect("batch after reset"), "4");
        assert_eq!(fake.starts(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn failed_request_does_not_cache_prelude_or_definitions() {
        let fake = FakeMaxima::new("reject");
        let service = fake.service(Duration::from_secs(2));
        let prelude = vec!["PRELOAD".to_string()];
        let defs = vec!["f(x) := x^2".to_string()];
        let err = service.batch(&prelude, &defs, "FAIL").unwrap_err();
        assert_eq!(err.kind(), MaximaErrorKind::Evaluation);
        assert!(err.message().contains("gave no result"), "{err}");
        assert!(service.is_running(), "a reported error keeps the process alive");
        assert_eq!(fake.starts(), 1);
        assert_eq!(fake.loads(), 1);
        assert_eq!(service.batch(&prelude, &defs, "2+2").expect("batch after error"), "4");
        assert_eq!(fake.starts(), 1, "the live process is reused");
        assert_eq!(fake.loads(), 2, "uncommitted prelude and definitions are sent again");
    }

    #[cfg(unix)]
    #[test]
    fn concurrent_requests_keep_their_own_answers() {
        use std::sync::Arc;
        let fake = FakeMaxima::new("concurrent");
        let service = Arc::new(fake.service(Duration::from_secs(2)));
        let first = Arc::clone(&service);
        let second = Arc::clone(&service);
        let one = std::thread::spawn(move || first.batch(&[], &[], "FIRST"));
        let two = std::thread::spawn(move || second.batch(&[], &[], "SECOND"));
        assert_eq!(one.join().expect("first worker").expect("first result"), "FIRST");
        assert_eq!(two.join().expect("second worker").expect("second result"), "SECOND");
        assert_eq!(fake.starts(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn timeout_restart_reloads_prelude_and_definitions() {
        let fake = FakeMaxima::new("restart-reload");
        let service = fake.service(Duration::from_millis(600));
        let prelude = vec!["PRELOAD".to_string()];
        let defs = vec!["f(x) := x^2".to_string()];
        assert_eq!(service.batch(&prelude, &defs, "2+2").expect("warm batch"), "4");
        assert_eq!((fake.starts(), fake.loads()), (1, 1));
        let err = service.batch(&prelude, &defs, "HANG").unwrap_err();
        assert_eq!(err.kind(), MaximaErrorKind::Timeout);
        assert!(!service.is_running());
        assert_eq!(service.batch(&prelude, &defs, "f(2)").expect("batch after restart"), "4");
        assert_eq!(fake.starts(), 2, "timeout must start a fresh Maxima process");
        assert_eq!(fake.loads(), 2, "prelude and definitions must reload after timeout");
    }

    #[cfg(unix)]
    #[test]
    fn reset_then_request_reloads_prelude_and_definitions() {
        let fake = FakeMaxima::new("reset-reload");
        let service = fake.service(Duration::from_secs(2));
        let prelude = vec!["PRELOAD".to_string()];
        let defs = vec!["f(x) := x^2".to_string()];
        assert_eq!(service.batch(&prelude, &defs, "2+2").expect("warm batch"), "4");
        service.reset();
        assert!(!service.is_running());
        assert_eq!(service.batch(&prelude, &defs, "f(2)").expect("batch after reset"), "4");
        assert_eq!((fake.starts(), fake.loads()), (2, 2));
    }

    #[cfg(unix)]
    #[test]
    fn independent_services_keep_isolated_state() {
        let fake = FakeMaxima::new("isolated");
        let first = fake.service(Duration::from_secs(2));
        let second = fake.service(Duration::from_secs(2));
        assert_eq!(first.batch(&[], &[], "FIRST").expect("first service"), "FIRST");
        assert_eq!(second.batch(&[], &[], "SECOND").expect("second service"), "SECOND");
        assert_eq!(fake.starts(), 2, "each document session owns its own process");
        assert_eq!(first.batch(&[], &[], "FIRST").expect("first service again"), "FIRST");
        assert_eq!(fake.starts(), 2, "each service reuses its own process");
    }

    #[test]
    #[ignore]
    #[cfg(not(target_arch = "wasm32"))]
    fn real_maxima_keeps_session_and_reset_clears_it() {
        let service = MaximaService::new();
        let prelude = vec!["display2d:false".to_string(), "ratprint:false".to_string()];
        assert_eq!(service.batch(&prelude, &[], "a:7").expect("set variable"), "7");
        assert_eq!(service.batch(&prelude, &[], "a+1").expect("use variable"), "8");
        let version = service.start().expect("version");
        assert!(!version.is_empty());
        service.reset();
        let out = service.batch(&prelude, &[], "a+1").expect("after reset");
        assert!(out.contains('a') && out.contains('1'), "state survived reset: {out}");
    }

    #[test]
    #[ignore]
    #[cfg(not(target_arch = "wasm32"))]
    fn real_maxima_error_keeps_process_alive() {
        let service = MaximaService::new();
        let prelude = vec!["display2d:false".to_string(), "ratprint:false".to_string()];
        let err = service.batch(&prelude, &[], "1/0").unwrap_err();
        assert!(err.message().contains("Maxima"), "{err}");
        assert_eq!(service.batch(&prelude, &[], "2+3").expect("batch after error"), "5");
    }

    #[test]
    #[ignore]
    #[cfg(not(target_arch = "wasm32"))]
    fn real_maxima_script_returns_tex_output() {
        let service = MaximaService::new();
        let prelude = vec!["display2d:false".to_string(), "ratprint:false".to_string()];
        let out = service.script(&prelude, &[], "tex(x^2)").expect("tex script");
        assert!(out.contains("$$x^2$$"), "{out}");
    }
}
