//! The channel between Mix and the Gecko host.
//!
//! The host's window script long-polls Mix for commands and posts what happens in its page
//! as events. The channel is a small HTTP/1.1 server on the loopback interface, on a port
//! the system picks and behind a token generated for the run, so nothing but the process
//! Mix started can use it. It is written on `std::net` on purpose: the two endpoints are
//! fixed, and a server crate would bring its own threads, dependencies and updates along.
//!
//! Commands are kept until the host asks for what comes after them, not until they are
//! sent: a poll whose answer never arrives (the host gave up on it, or the connection
//! dropped) has to find its commands again on the next poll.

use std::collections::{BTreeMap, VecDeque};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex};
use serde::{Deserialize, Serialize};

use super::{Extension, ExtensionFailure, Status};

/// How long a poll for commands is held. The host gives up on a poll after 30 s and counts
/// it as a failure, so the answer has to come well before that.
const POLL_HOLD: Duration = Duration::from_secs(20);
/// A connection that sends nothing for this long is dropped.
const READ_TIMEOUT: Duration = Duration::from_secs(10);
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_HEAD: usize = 16 * 1024;
const MAX_BODY: usize = 1024 * 1024;

/// What the host is asked to do. The names are the ones its window script switches on.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Command {
    /// Open a tab in the host with this id. `url` loads when it is not empty and the tab
    /// becomes the one on screen when `active` is set.
    OpenTab {
        tab: String,
        url: String,
        active: bool,
    },
    /// Close a tab in the host.
    CloseTab {
        tab: String,
    },
    /// Make a tab the one on screen in the host.
    SelectTab {
        tab: String,
    },
    /// Put the host's tabs in this order, the order the strip shows them in.
    OrderTabs {
        tabs: Vec<String>,
    },
    Navigate {
        url: String,
    },
    GoBack,
    GoForward,
    Reload,
    Stop,
    /// Load an unpacked extension from a directory, for this session of the host.
    InstallExtension {
        path: String,
    },
    /// Scale the page to this level (1.0 is 100%).
    SetZoom {
        level: f64,
    },
    /// Search the page for text: a fresh query when `restart`, else the next match in the
    /// direction `backward`.
    Find {
        text: String,
        backward: bool,
        restart: bool,
    },
    /// Open the runtime's print preview for the page on screen.
    Print,
    /// Mute or unmute the page's audio.
    SetMuted {
        muted: bool,
    },
    /// Capture the page (the whole page when `full`) as a png in the host's profile.
    Screenshot {
        full: bool,
    },
    /// The key combinations to listen for in the host window. A combination the reader
    /// presses is reported back as a `shortcut` event for Mix to resolve and run.
    BindShortcuts {
        combos: Vec<String>,
    },
    /// Have the runtime write a download it handles itself (a blob: or data: url) to this
    /// path, which Mix picked in its downloads folder.
    DownloadTo {
        id: u64,
        path: String,
    },
    /// Stop the runtime's own copy of a download: Mix fetches the url itself instead.
    DownloadCancel {
        id: u64,
    },
    /// Answer the page's permission question with this id.
    PermissionAnswer {
        id: u64,
        allow: bool,
    },
    /// Leave the page's fullscreen mode.
    ExitFullscreen,
    Quit,
}

/// What the host reports about itself and its page.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Event {
    Ready {
        runtime: String,
        app: String,
    },
    State {
        /// The host tab this page state belongs to.
        tab: String,
        url: String,
        title: String,
        loading: bool,
        #[serde(rename = "canGoBack")]
        can_go_back: bool,
        #[serde(rename = "canGoForward")]
        can_go_forward: bool,
    },
    /// The host opened a tab of its own (an extension asked for one).
    TabOpened {
        tab: String,
        url: String,
    },
    /// The host closed a tab of its own (an extension removed one).
    TabClosed {
        tab: String,
    },
    /// The host made another tab the one on screen (an extension activated one).
    TabSelected {
        tab: String,
    },
    /// The host's tabs changed order (an extension moved one).
    TabsOrdered {
        tabs: Vec<String>,
    },
    Extensions {
        list: Vec<Extension>,
    },
    ExtensionError {
        path: String,
        error: String,
    },
    Report {
        #[serde(rename = "apiCalls")]
        api_calls: BTreeMap<String, Vec<String>>,
        extensions: Vec<Extension>,
    },
    /// The reader pressed a key combination bound to a shortcut inside the host window.
    Shortcut {
        combo: String,
    },
    /// The page's search found a match (or ran out of them).
    FindResult {
        tab: String,
        found: bool,
    },
    /// The page asked for a new window; Mix opens its address in a tab of its own.
    Popup {
        tab: String,
        url: String,
    },
    /// Whether the page is making sound, and whether its audio is muted.
    Audio {
        tab: String,
        playing: bool,
        muted: bool,
    },
    /// The favicon the page asked for.
    Icon {
        tab: String,
        url: String,
    },
    /// The capture a `screenshot` command took, as a file the host wrote.
    Screenshot {
        tab: String,
        path: String,
    },
    ScreenshotFailed {
        tab: String,
        error: String,
    },
    /// The page started a download; Mix decides where the file goes and how it is fetched.
    Download {
        tab: String,
        id: u64,
        url: String,
        name: String,
    },
    /// A download the runtime wrote itself reached its target.
    DownloadDone {
        id: u64,
    },
    DownloadFailed {
        id: u64,
        error: String,
    },
    /// The page asked for a permission, named the way Mix's prompt names it.
    PermissionRequest {
        tab: String,
        id: u64,
        origin: String,
        kind: String,
    },
    /// The page entered (`on`) or left fullscreen.
    Fullscreen {
        tab: String,
        on: bool,
    },
    Log {
        level: String,
        text: String,
    },
}

/// Where an event goes besides the status: Mix's log and the frontend.
pub type Sink = Arc<dyn Fn(&Event, &Status) + Send + Sync>;

/// A channel that is open. Dropping one does not close it; [`Channel::stop`] does.
pub struct Channel {
    shared: Arc<Shared>,
    port: u16,
    token: String,
    server: Option<JoinHandle<()>>,
}

struct Shared {
    state: Mutex<State>,
    /// Signalled when a command is queued and when the channel is closed.
    wake: Condvar,
}

struct State {
    /// The number of the last command queued.
    seq: u64,
    /// The commands the host has not fetched, with their numbers.
    queued: VecDeque<(u64, Command)>,
    closing: bool,
    status: Status,
    sink: Option<Sink>,
}

impl State {
    fn apply(&mut self, event: &Event) {
        let status = &mut self.status;
        match event {
            Event::Ready { runtime, .. } => {
                status.ready = true;
                status.runtime = runtime.clone();
            }
            Event::State {
                tab,
                url,
                title,
                loading,
                can_go_back,
                can_go_forward,
            } => {
                status.tab = tab.clone();
                status.url = url.clone();
                status.title = title.clone();
                status.loading = *loading;
                status.can_go_back = *can_go_back;
                status.can_go_forward = *can_go_forward;
            }
            Event::Extensions { list } => {
                status.extensions = list.clone();
                // A directory that loaded is no longer one that failed.
                status
                    .extension_errors
                    .retain(|failure| !list.iter().any(|ext| ext.path == failure.path));
            }
            Event::Report { extensions, .. } => status.extensions = extensions.clone(),
            Event::ExtensionError { path, error } => {
                status
                    .extension_errors
                    .retain(|failure| &failure.path != path);
                status.extension_errors.push(ExtensionFailure {
                    path: path.clone(),
                    error: error.clone(),
                });
            }
            Event::Log { .. }
            | Event::Shortcut { .. }
            | Event::TabOpened { .. }
            | Event::TabClosed { .. }
            | Event::TabSelected { .. }
            | Event::TabsOrdered { .. }
            | Event::FindResult { .. }
            | Event::Popup { .. }
            | Event::Audio { .. }
            | Event::Icon { .. }
            | Event::Screenshot { .. }
            | Event::ScreenshotFailed { .. }
            | Event::Download { .. }
            | Event::DownloadDone { .. }
            | Event::DownloadFailed { .. }
            | Event::PermissionRequest { .. }
            | Event::Fullscreen { .. } => {}
        }
    }
}

/// The channel of the host that is running, if one is.
static CHANNEL: Mutex<Option<Channel>> = Mutex::new(None);

/// Opens the channel for a host that is starting and returns what the host is told: the
/// address and the token. Only one host runs at a time, so a second channel is refused.
pub fn start(sink: Sink) -> Result<(String, String), String> {
    let mut guard = CHANNEL.lock();
    if guard.is_some() {
        return Err("a Gecko host is already running".to_string());
    }
    let channel = Channel::bind(sink, POLL_HOLD)?;
    let (url, token) = (channel.url(), channel.token().to_string());
    crate::logging::info(&format!("gecko: channel on {url}"));
    *guard = Some(channel);
    Ok((url, token))
}

/// Closes the channel: a poll that is waiting is answered at once and the server thread
/// ends. Commands that were not fetched go away with it.
pub fn stop() {
    let channel = CHANNEL.lock().take();
    if let Some(channel) = channel {
        channel.stop();
    }
}

/// Queues a command for the host. Fails when no host is running.
pub fn send(command: Command) -> Result<(), String> {
    let guard = CHANNEL.lock();
    match guard.as_ref() {
        Some(channel) => {
            channel.send(command);
            Ok(())
        }
        None => Err("the Gecko view is not running".to_string()),
    }
}

/// What the view is doing: empty when no host is running.
pub fn status() -> Status {
    let guard = CHANNEL.lock();
    guard.as_ref().map(Channel::status).unwrap_or_default()
}

impl Channel {
    /// Opens a channel on a port the system picks.
    pub fn bind(sink: Sink, hold: Duration) -> Result<Self, String> {
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .map_err(|err| format!("cannot open the channel to the Gecko host: {err}"))?;
        let port = listener
            .local_addr()
            .map_err(|err| format!("cannot read the channel's port: {err}"))?
            .port();
        let token = super::random_hex(32);
        let state = State {
            seq: 0,
            queued: VecDeque::new(),
            closing: false,
            status: Status {
                running: true,
                ..Status::default()
            },
            sink: Some(sink),
        };
        let shared = Arc::new(Shared {
            state: Mutex::new(state),
            wake: Condvar::new(),
        });
        let (thread_token, thread_shared) = (token.clone(), Arc::clone(&shared));
        let server = thread::Builder::new()
            .name("gecko-channel".to_string())
            .spawn(move || serve(listener, &thread_token, &thread_shared, hold))
            .map_err(|err| format!("cannot start the channel thread: {err}"))?;
        Ok(Self {
            shared,
            port,
            token,
            server: Some(server),
        })
    }

    /// The address the host is given.
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// The token every request has to carry.
    pub fn token(&self) -> &str {
        &self.token
    }

    /// Queues a command. The next poll of the host gets it.
    pub fn send(&self, command: Command) {
        let mut state = self.shared.state.lock();
        state.seq += 1;
        let seq = state.seq;
        state.queued.push_back((seq, command));
        drop(state);
        self.shared.wake.notify_all();
    }

    pub fn status(&self) -> Status {
        self.shared.state.lock().status.clone()
    }

    /// Closes the channel and waits for the server thread to end.
    pub fn stop(mut self) {
        self.shared.state.lock().closing = true;
        self.shared.wake.notify_all();
        // The server thread is blocked in accept(); connecting to it is what wakes it.
        let _ = TcpStream::connect(("127.0.0.1", self.port));
        if let Some(server) = self.server.take() {
            let _ = server.join();
        }
    }
}

fn serve(listener: TcpListener, token: &str, shared: &Arc<Shared>, hold: Duration) {
    for stream in listener.incoming() {
        let Ok(stream) = stream else {
            continue;
        };
        if shared.state.lock().closing {
            break;
        }
        let (token, shared) = (token.to_string(), Arc::clone(shared));
        // One thread per request: a poll holds its connection for the whole wait, and an
        // event must not queue up behind it.
        let spawned = thread::Builder::new()
            .name("gecko-request".to_string())
            .spawn(move || {
                let _ = handle(stream, &token, &shared, hold);
            });
        if spawned.is_err() {
            break;
        }
    }
}

fn handle(
    mut stream: TcpStream,
    token: &str,
    shared: &Shared,
    hold: Duration,
) -> std::io::Result<()> {
    stream.set_read_timeout(Some(READ_TIMEOUT))?;
    stream.set_write_timeout(Some(WRITE_TIMEOUT))?;
    let response = match read_request(&mut stream) {
        Ok(request) => route(&request, token, shared, hold),
        Err(reason) => Response::status(400, reason),
    };
    stream.write_all(&response.to_bytes())?;
    stream.flush()
}

struct Request {
    method: String,
    target: String,
    authorization: Option<String>,
    body: Vec<u8>,
}

/// Reads one request. The host sends nothing but these two requests, so anything unusual is
/// refused rather than understood.
fn read_request(stream: &mut TcpStream) -> Result<Request, &'static str> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        if let Some(end) = find(&buffer, b"\r\n\r\n") {
            break end;
        }
        if buffer.len() > MAX_HEAD {
            return Err("the request head is too long");
        }
        let read = stream
            .read(&mut chunk)
            .map_err(|_| "the request could not be read")?;
        if read == 0 {
            return Err("the connection ended inside the request head");
        }
        buffer.extend_from_slice(&chunk[..read]);
    };

    let head = String::from_utf8_lossy(&buffer[..head_end]).into_owned();
    let mut lines = head.split("\r\n");
    let mut parts = lines.next().unwrap_or_default().split(' ');
    let method = parts.next().unwrap_or_default().to_string();
    let target = parts.next().unwrap_or_default().to_string();
    let mut authorization = None;
    let mut length = 0usize;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        if name.eq_ignore_ascii_case("authorization") {
            authorization = Some(value.to_string());
        } else if name.eq_ignore_ascii_case("content-length") {
            length = value
                .parse()
                .map_err(|_| "Content-Length is not a number")?;
        } else if name.eq_ignore_ascii_case("transfer-encoding") {
            return Err("a chunked request body is not supported");
        }
    }
    if length > MAX_BODY {
        return Err("the request body is too long");
    }
    let mut body = buffer[head_end + 4..].to_vec();
    while body.len() < length {
        let read = stream
            .read(&mut chunk)
            .map_err(|_| "the request body could not be read")?;
        if read == 0 {
            return Err("the connection ended inside the request body");
        }
        body.extend_from_slice(&chunk[..read]);
    }
    body.truncate(length);
    Ok(Request {
        method,
        target,
        authorization,
        body,
    })
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn route(request: &Request, token: &str, shared: &Shared, hold: Duration) -> Response {
    let (path, query) = request
        .target
        .split_once('?')
        .unwrap_or((&request.target, ""));
    if !authorized(request, token) {
        return Response::status(401, "the token is missing or wrong");
    }
    match (request.method.as_str(), path) {
        ("GET", "/next") => next(query, shared, hold),
        ("POST", "/event") => event(&request.body, shared),
        _ => Response::status(404, "no such endpoint"),
    }
}

fn authorized(request: &Request, token: &str) -> bool {
    request.authorization.as_deref().is_some_and(|value| {
        value
            .strip_prefix("Bearer ")
            .is_some_and(|given| same_secret(given, token))
    })
}

/// Compares two secrets without saying how much of a wrong one was right.
fn same_secret(given: &str, token: &str) -> bool {
    let (given, token) = (given.as_bytes(), token.as_bytes());
    let mut difference = (given.len() ^ token.len()) as u8;
    for (a, b) in given.iter().zip(token) {
        difference |= a ^ b;
    }
    difference == 0
}

#[derive(Serialize)]
struct Poll {
    seq: u64,
    commands: Vec<Command>,
}

/// Answers a poll for commands: at once when there are some, otherwise after holding it.
fn next(query: &str, shared: &Shared, hold: Duration) -> Response {
    let after = query_value(query, "after")
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(0);
    let deadline = Instant::now() + hold;
    let mut state = shared.state.lock();
    // Asking for what comes after a command is what says it was received.
    state.queued.retain(|(seq, _)| *seq > after);
    while !state.closing && state.queued.is_empty() && Instant::now() < deadline {
        shared.wake.wait_until(&mut state, deadline);
    }
    if state.closing {
        return Response::status(503, "the channel is closed");
    }
    let commands = state
        .queued
        .iter()
        .map(|(_, command)| command.clone())
        .collect();
    Response::json(&Poll {
        seq: state.seq,
        commands,
    })
}

fn query_value<'a>(query: &'a str, name: &str) -> Option<&'a str> {
    query.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        (key == name).then_some(value)
    })
}

#[derive(Serialize)]
struct Ack {
    ok: bool,
}

/// Takes an event the host posted: it changes the status, then goes to the sink.
fn event(body: &[u8], shared: &Shared) -> Response {
    let event: Event = match serde_json::from_slice(body) {
        Ok(event) => event,
        Err(err) => {
            crate::logging::warn(&format!(
                "gecko: the host posted an event Mix cannot read: {err}"
            ));
            return Response::status(400, "the event could not be read");
        }
    };
    let (status, sink) = {
        let mut state = shared.state.lock();
        state.apply(&event);
        (state.status.clone(), state.sink.clone())
    };
    // Outside the lock: the sink talks to the frontend, and the host's next request must
    // not wait behind it.
    if let Some(sink) = sink {
        sink(&event, &status);
    }
    Response::json(&Ack { ok: true })
}

struct Response {
    code: u16,
    reason: &'static str,
    content_type: &'static str,
    body: Vec<u8>,
}

impl Response {
    fn status(code: u16, reason: &'static str) -> Self {
        Self {
            code,
            reason,
            content_type: "text/plain; charset=utf-8",
            body: reason.as_bytes().to_vec(),
        }
    }

    fn json<T: Serialize>(value: &T) -> Self {
        match serde_json::to_vec(value) {
            Ok(body) => Self {
                code: 200,
                reason: "ok",
                content_type: "application/json",
                body,
            },
            Err(_) => Self::status(500, "the answer could not be written"),
        }
    }

    fn to_bytes(&self) -> Vec<u8> {
        let head = format!(
            "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            self.code,
            self.reason,
            self.content_type,
            self.body.len()
        );
        let mut bytes = head.into_bytes();
        bytes.extend_from_slice(&self.body);
        bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    /// A channel with a short hold, and the events its sink saw.
    fn channel(hold: Duration) -> (Channel, Arc<Mutex<Vec<String>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink: Sink = {
            let seen = Arc::clone(&seen);
            Arc::new(move |event, _| seen.lock().push(format!("{event:?}")))
        };
        (Channel::bind(sink, hold).unwrap(), seen)
    }

    /// One request and its answer, as a real client makes it.
    fn ask(
        channel: &Channel,
        method: &str,
        target: &str,
        token: Option<&str>,
        body: Option<&str>,
    ) -> (u16, String) {
        let mut stream = TcpStream::connect(("127.0.0.1", channel.port)).unwrap();
        let mut head = format!("{method} {target} HTTP/1.1\r\nHost: 127.0.0.1\r\n");
        if let Some(token) = token {
            head.push_str(&format!("Authorization: Bearer {token}\r\n"));
        }
        if let Some(body) = body {
            head.push_str(&format!(
                "Content-Type: application/json\r\nContent-Length: {}\r\n",
                body.len()
            ));
        }
        head.push_str("\r\n");
        stream.write_all(head.as_bytes()).unwrap();
        if let Some(body) = body {
            stream.write_all(body.as_bytes()).unwrap();
        }
        // The answer ends when the server closes the connection.
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        let (head, body) = answer.split_once("\r\n\r\n").unwrap();
        let code = head.split(' ').nth(1).unwrap().parse().unwrap();
        (code, body.to_string())
    }

    fn poll(channel: &Channel, after: u64) -> (u16, serde_json::Value) {
        let token = channel.token().to_string();
        let (code, body) = ask(
            channel,
            "GET",
            &format!("/next?after={after}"),
            Some(&token),
            None,
        );
        (code, serde_json::from_str(&body).unwrap())
    }

    fn post(channel: &Channel, body: &str) -> (u16, String) {
        let token = channel.token().to_string();
        ask(channel, "POST", "/event", Some(&token), Some(body))
    }

    #[test]
    fn a_request_without_the_token_is_refused() {
        let (channel, seen) = channel(Duration::from_millis(200));
        assert_eq!(ask(&channel, "GET", "/next?after=0", None, None).0, 401);
        assert_eq!(
            ask(&channel, "GET", "/next?after=0", Some("wrong"), None).0,
            401
        );
        assert_eq!(
            ask(&channel, "POST", "/event", None, Some(r#"{"type":"log"}"#)).0,
            401
        );
        assert!(seen.lock().is_empty(), "a refused event reached the sink");
        assert!(!channel.status().ready);
        channel.stop();
    }

    #[test]
    fn a_queued_command_reaches_the_host_until_it_asks_for_the_next_one() {
        let (channel, _) = channel(Duration::from_millis(200));
        channel.send(Command::Navigate {
            url: "https://example.com/".to_string(),
        });
        channel.send(Command::Reload);

        let (code, answer) = poll(&channel, 0);
        assert_eq!(code, 200);
        assert_eq!(
            answer,
            serde_json::json!({
                "seq": 2,
                "commands": [
                    { "type": "navigate", "url": "https://example.com/" },
                    { "type": "reload" },
                ],
            })
        );

        // The host never got the answer above (it gave up on the poll): the commands are
        // still there for the next one.
        let (_, again) = poll(&channel, 0);
        assert_eq!(again["commands"].as_array().unwrap().len(), 2);

        let (_, rest) = poll(&channel, 2);
        assert_eq!(rest, serde_json::json!({ "seq": 2, "commands": [] }));
        let (_, gone) = poll(&channel, 0);
        assert_eq!(gone["commands"].as_array().unwrap().len(), 0);
        channel.stop();
    }

    #[test]
    fn a_poll_is_held_until_a_command_arrives() {
        let (channel, _) = channel(Duration::from_secs(30));
        let (sender, receiver) = mpsc::channel();
        let port = channel.port;
        let token = channel.token().to_string();
        let waiting = thread::spawn(move || {
            let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
            let head = format!(
                "GET /next?after=0 HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\n\r\n"
            );
            stream.write_all(head.as_bytes()).unwrap();
            let mut answer = String::new();
            stream.read_to_string(&mut answer).unwrap();
            sender.send(answer).unwrap();
        });
        // The poll has to be waiting before the command is queued, or the test proves
        // nothing.
        thread::sleep(Duration::from_millis(300));
        channel.send(Command::GoBack);
        let answer = receiver
            .recv_timeout(Duration::from_secs(5))
            .expect("the held poll was not answered");
        assert!(answer.contains(r#"[{"type":"go-back"}]"#), "{answer}");
        waiting.join().unwrap();
        channel.stop();
    }

    #[test]
    fn a_poll_with_nothing_to_deliver_ends_by_itself() {
        let (channel, _) = channel(Duration::from_millis(300));
        let started = Instant::now();
        let (code, answer) = poll(&channel, 7);
        assert_eq!(code, 200);
        assert_eq!(answer, serde_json::json!({ "seq": 0, "commands": [] }));
        assert!(started.elapsed() >= Duration::from_millis(250));
        channel.stop();
    }

    #[test]
    fn an_event_changes_the_status_and_reaches_the_sink() {
        let (channel, seen) = channel(Duration::from_millis(200));
        assert!(channel.status().running && !channel.status().ready);

        assert_eq!(
            post(
                &channel,
                r#"{"type":"ready","runtime":"153.9.0","app":"Firefox"}"#
            )
            .0,
            200
        );
        assert_eq!(
            post(
                &channel,
                r#"{"type":"state","tab":"1","url":"https://example.com/a","title":"A","loading":true,"canGoBack":false,"canGoForward":true}"#
            )
            .0,
            200
        );
        assert_eq!(
            post(
                &channel,
                r#"{"type":"extensions","list":[{"id":"a@example","name":"A","version":"1.0","path":"C:\\a","active":true}]}"#
            )
            .0,
            200
        );

        let status = channel.status();
        assert!(status.ready);
        assert_eq!(status.runtime, "153.9.0");
        assert_eq!(status.tab, "1");
        assert_eq!(status.url, "https://example.com/a");
        assert_eq!(status.title, "A");
        assert!(status.loading && status.can_go_forward && !status.can_go_back);
        assert_eq!(
            status.extensions,
            vec![Extension {
                id: "a@example".to_string(),
                name: "A".to_string(),
                version: "1.0".to_string(),
                path: "C:\\a".to_string(),
                active: true,
            }]
        );
        assert_eq!(seen.lock().len(), 3);
        channel.stop();
    }

    #[test]
    fn an_event_that_is_not_one_changes_nothing() {
        let (channel, seen) = channel(Duration::from_millis(200));
        let (code, _) = post(&channel, "not json");
        assert_eq!(code, 400);
        let (code, _) = post(&channel, r#"{"type":"teleport"}"#);
        assert_eq!(code, 400);
        assert!(seen.lock().is_empty());
        assert!(!channel.status().ready);
        channel.stop();
    }

    #[test]
    fn a_closed_channel_answers_a_held_poll_at_once() {
        let (channel, _) = channel(Duration::from_secs(30));
        let (sender, receiver) = mpsc::channel();
        let port = channel.port;
        let token = channel.token().to_string();
        let waiting = thread::spawn(move || {
            let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
            let head = format!(
                "GET /next?after=0 HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\n\r\n"
            );
            stream.write_all(head.as_bytes()).unwrap();
            let mut answer = String::new();
            stream.read_to_string(&mut answer).unwrap();
            sender.send(answer).unwrap();
        });
        thread::sleep(Duration::from_millis(300));
        let started = Instant::now();
        channel.stop();
        let answer = receiver
            .recv_timeout(Duration::from_secs(5))
            .expect("the held poll was not answered after the channel closed");
        assert!(answer.starts_with("HTTP/1.1 503 "), "{answer}");
        assert!(started.elapsed() < Duration::from_secs(3));
        waiting.join().unwrap();
    }

    #[test]
    fn the_commands_and_events_carry_the_names_the_host_uses() {
        let commands = [
            (
                Command::OpenTab {
                    tab: "2".into(),
                    url: "https://example.com/".into(),
                    active: true,
                },
                r#"{"type":"open-tab","tab":"2","url":"https://example.com/","active":true}"#,
            ),
            (
                Command::CloseTab { tab: "2".into() },
                r#"{"type":"close-tab","tab":"2"}"#,
            ),
            (
                Command::SelectTab { tab: "1".into() },
                r#"{"type":"select-tab","tab":"1"}"#,
            ),
            (
                Command::OrderTabs {
                    tabs: vec!["2".into(), "1".into()],
                },
                r#"{"type":"order-tabs","tabs":["2","1"]}"#,
            ),
            (
                Command::Navigate { url: "u".into() },
                r#"{"type":"navigate","url":"u"}"#,
            ),
            (Command::GoBack, r#"{"type":"go-back"}"#),
            (Command::GoForward, r#"{"type":"go-forward"}"#),
            (Command::Reload, r#"{"type":"reload"}"#),
            (Command::Stop, r#"{"type":"stop"}"#),
            (Command::Quit, r#"{"type":"quit"}"#),
            (
                Command::SetZoom { level: 1.25 },
                r#"{"type":"set-zoom","level":1.25}"#,
            ),
            (
                Command::Find {
                    text: "mix".into(),
                    backward: true,
                    restart: false,
                },
                r#"{"type":"find","text":"mix","backward":true,"restart":false}"#,
            ),
            (Command::Print, r#"{"type":"print"}"#),
            (
                Command::BindShortcuts {
                    combos: vec!["ctrl+t".into()],
                },
                r#"{"type":"bind-shortcuts","combos":["ctrl+t"]}"#,
            ),
            (
                Command::SetMuted { muted: true },
                r#"{"type":"set-muted","muted":true}"#,
            ),
            (
                Command::Screenshot { full: true },
                r#"{"type":"screenshot","full":true}"#,
            ),
            (
                Command::DownloadTo {
                    id: 3,
                    path: "C:/d/a.txt".into(),
                },
                r#"{"type":"download-to","id":3,"path":"C:/d/a.txt"}"#,
            ),
            (
                Command::DownloadCancel { id: 3 },
                r#"{"type":"download-cancel","id":3}"#,
            ),
            (
                Command::PermissionAnswer { id: 4, allow: true },
                r#"{"type":"permission-answer","id":4,"allow":true}"#,
            ),
            (Command::ExitFullscreen, r#"{"type":"exit-fullscreen"}"#),
        ];
        for (command, json) in commands {
            assert_eq!(serde_json::to_string(&command).unwrap(), json);
        }

        // One of every event, as the host's window script writes it.
        let events = [
            r#"{"type":"ready","runtime":"153.9.0","app":"Firefox"}"#,
            r#"{"type":"state","tab":"1","url":"u","title":"t","loading":false,"canGoBack":true,"canGoForward":false}"#,
            r#"{"type":"tab-opened","tab":"2","url":"https://example.org/"}"#,
            r#"{"type":"tab-closed","tab":"2"}"#,
            r#"{"type":"tab-selected","tab":"1"}"#,
            r#"{"type":"tabs-ordered","tabs":["2","1"]}"#,
            r#"{"type":"extensions","list":[]}"#,
            r#"{"type":"extension-error","path":"p","error":"e"}"#,
            r#"{"type":"report","apiCalls":{"a@example":["tabs.create"]},"extensions":[]}"#,
            r#"{"type":"log","level":"warn","text":"t"}"#,
            r#"{"type":"shortcut","combo":"ctrl+t"}"#,
            r#"{"type":"find-result","tab":"1","found":true}"#,
            r#"{"type":"popup","tab":"1","url":"https://example.org/"}"#,
            r#"{"type":"audio","tab":"1","playing":true,"muted":false}"#,
            r#"{"type":"icon","tab":"1","url":"https://example.org/favicon.ico"}"#,
            r#"{"type":"screenshot","tab":"1","path":"C:/tmp/shot.png"}"#,
            r#"{"type":"screenshot-failed","tab":"1","error":"e"}"#,
            r#"{"type":"download","tab":"1","id":1,"url":"https://example.org/f.zip","name":"f.zip"}"#,
            r#"{"type":"download-done","id":2}"#,
            r#"{"type":"download-failed","id":2,"error":"e"}"#,
            r#"{"type":"permission-request","tab":"1","id":3,"origin":"https://example.org","kind":"notifications"}"#,
            r#"{"type":"fullscreen","tab":"1","on":true}"#,
        ];
        for json in events {
            let event: Event = serde_json::from_str(json).unwrap();
            let back = match event {
                Event::Ready { runtime, app } => format!("ready {runtime} {app}"),
                Event::State {
                    tab, url, title, ..
                } => format!("state {tab} {url} {title}"),
                Event::TabOpened { tab, url } => format!("tab-opened {tab} {url}"),
                Event::TabClosed { tab } => format!("tab-closed {tab}"),
                Event::TabSelected { tab } => format!("tab-selected {tab}"),
                Event::TabsOrdered { tabs } => format!("tabs-ordered {}", tabs.join(",")),
                Event::Extensions { list } => format!("extensions {}", list.len()),
                Event::ExtensionError { path, error } => format!("error {path} {error}"),
                Event::Report { api_calls, .. } => {
                    format!("report {}", api_calls["a@example"][0])
                }
                Event::Log { level, text } => format!("log {level} {text}"),
                Event::Shortcut { combo } => format!("shortcut {combo}"),
                Event::FindResult { tab, found } => format!("find {tab} {found}"),
                Event::Popup { tab, url } => format!("popup {tab} {url}"),
                Event::Audio {
                    tab,
                    playing,
                    muted,
                } => format!("audio {tab} {playing} {muted}"),
                Event::Icon { tab, url } => format!("icon {tab} {url}"),
                Event::Screenshot { tab, path } => format!("screenshot {tab} {path}"),
                Event::ScreenshotFailed { tab, error } => {
                    format!("screenshot-failed {tab} {error}")
                }
                Event::Download { tab, id, name, .. } => format!("download {tab} {id} {name}"),
                Event::DownloadDone { id } => format!("download-done {id}"),
                Event::DownloadFailed { id, error } => format!("download-failed {id} {error}"),
                Event::PermissionRequest {
                    tab,
                    id,
                    origin,
                    kind,
                } => format!("permission {tab} {id} {origin} {kind}"),
                Event::Fullscreen { tab, on } => format!("fullscreen {tab} {on}"),
            };
            assert!(!back.is_empty(), "{json}");
        }
    }

    #[test]
    fn a_wrong_token_is_wrong_however_much_of_it_is_right() {
        assert!(same_secret("abcdef", "abcdef"));
        assert!(!same_secret("abcde", "abcdef"));
        assert!(!same_secret("abcdeg", "abcdef"));
        assert!(!same_secret("", "abcdef"));
    }

    #[test]
    fn a_closed_channel_is_gone() {
        // The one a host uses goes through `start` and `stop`; this is what they do to it.
        let sink: Sink = Arc::new(|_, _| {});
        let channel = Channel::bind(sink, Duration::from_millis(200)).unwrap();
        let port = channel.port;
        assert!(TcpStream::connect(("127.0.0.1", port)).is_ok());
        channel.stop();
        // The server thread ended with the channel, so nothing listens on the port any more.
        assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
    }
}
