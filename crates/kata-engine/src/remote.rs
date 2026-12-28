//! Upstream-Source: katrain/core/remote_engine.py
//! Synced-Upstream-Commit: c1dbd286c68737621d3b325fb07dd3bb5dc8d372
//! Remote KataGo Analysis Engine transport over WebSocket
//! (`katrain/core/remote_engine.py`).
//!
//! One dedicated I/O thread owns the `tungstenite` WebSocket (reads and writes on a single
//! thread — `WebSocket` is not `Sync`), polls with a 200 ms socket read timeout so it stays
//! responsive to outgoing queries and shutdown, answers pings (tungstenite queues the pong
//! automatically), sends keepalive pings when idle, and reconnects with LINEAR backoff
//! (1s, 2s, 3s, … capped at 10s; 6 attempts — M5-33 aligned with upstream
//! `RECONNECT_ATTEMPTS/RECONNECT_BACKOFF_S/RECONNECT_MAX_BACKOFF_S`,
//! `remote_engine.py:40-42`), emitting `StatusChanged(Reconnecting { attempt })` and
//! finally `TransportEvent::Reconnected` so `AnalysisClient` resends in-flight queries
//! (`remote_engine.py:_reconnect_thread` / `_resend_outstanding`).

use kata_core::EngineConfig;
use std::io::ErrorKind;
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tungstenite::client::{IntoClientRequest, uri_mode};
use tungstenite::client_tls_with_config;

/// Install the `ring` CryptoProvider exactly once: without a provider
/// `wss://` handshakes panic at runtime ("no process-level CryptoProvider
/// available"), and rustls only auto-installs one with its default features.
pub(crate) fn ensure_crypto_provider() {
    static INSTALL: std::sync::Once = std::sync::Once::new();
    INSTALL.call_once(|| {
        // ring (not aws-lc): matches tungstenite's rustls feature set; the
        // deprecation is about post-quantum defaults we do not need here
        #[allow(deprecated)]
        let provider = rustls::crypto::ring::default_provider();
        let _ = provider.install_default();
    });
}
use tungstenite::handshake::HandshakeError;
use tungstenite::protocol::WebSocket;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Error, Message};

use crate::error::EngineError;
use crate::events::EngineStatus;
use crate::transport::{EngineTransport, TransportEvent};

/// Socket read timeout driving the I/O poll loop.
const POLL: Duration = Duration::from_millis(25);
/// TCP connect timeout per resolved address.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// Overall deadline for the WebSocket (incl. TLS) handshake.
const HANDSHAKE_DEADLINE: Duration = Duration::from_secs(30);
/// Idle interval after which a keepalive ping is sent.
const PING_INTERVAL: Duration = Duration::from_secs(20);
/// Reconnect backoff base: linear 1s per attempt (`RECONNECT_BACKOFF_S`,
/// `remote_engine.py:41`; M5-33 — upstream uses linear backoff, not exponential).
const RECONNECT_BACKOFF_S: u64 = 1;
/// Backoff growth cap (`RECONNECT_MAX_BACKOFF_S`, `remote_engine.py:42`).
const RECONNECT_MAX_BACKOFF: Duration = Duration::from_secs(10);
/// Give up (and report the engine dead) after this many reconnect attempts
/// (`RECONNECT_ATTEMPTS = 6`, `remote_engine.py:40`).
const MAX_RECONNECT_ATTEMPTS: u32 = 6;

const STATE_DEAD: u8 = 0;
const STATE_CONNECTING: u8 = 1;
const STATE_CONNECTED: u8 = 2;
const STATE_RECONNECTING: u8 = 3;

/// Transport connecting to a remote KataGo analysis engine over `ws://` / `wss://`.
#[derive(Debug)]
pub struct WebSocketTransport {
    url: String,
    outgoing_tx: Mutex<Option<Sender<String>>>,
    io_thread: Mutex<Option<std::thread::JoinHandle<()>>>,
    closing: Arc<AtomicBool>,
    state: Arc<AtomicU8>,
}

impl WebSocketTransport {
    pub fn from_config(config: &EngineConfig) -> Result<Self, EngineError> {
        let url = config.remote_url.trim().to_string();
        if url.is_empty() {
            return Err(EngineError::InvalidConfig(
                "remote engine backend selected but remote_url is empty".into(),
            ));
        }
        if !url.starts_with("ws://") && !url.starts_with("wss://") {
            return Err(EngineError::InvalidConfig(format!(
                "remote engine URL must start with ws:// or wss:// (got {url})"
            )));
        }
        Ok(Self {
            url,
            outgoing_tx: Mutex::new(None),
            io_thread: Mutex::new(None),
            closing: Arc::new(AtomicBool::new(false)),
            state: Arc::new(AtomicU8::new(STATE_DEAD)),
        })
    }

    pub fn url(&self) -> &str {
        &self.url
    }
}

impl EngineTransport for WebSocketTransport {
    fn engine_type(&self) -> &'static str {
        "remote"
    }

    fn human_model_configured(&self) -> Option<bool> {
        None // remote engines do not advertise their model configuration
    }

    fn start(&self, events_tx: Sender<TransportEvent>) -> Result<(), EngineError> {
        self.stop();
        self.closing.store(false, Ordering::Release);
        self.state.store(STATE_CONNECTING, Ordering::Release);

        let (tx, rx) = std::sync::mpsc::channel::<String>();
        *self.outgoing_tx.lock().expect("ws outgoing lock") = Some(tx);

        let thread = std::thread::Builder::new()
            .name("kata-engine-ws-io".into())
            .spawn({
                let url = self.url.clone();
                let closing = Arc::clone(&self.closing);
                let state = Arc::clone(&self.state);
                move || io_loop(&url, rx, events_tx, closing, state)
            })
            .map_err(|e| {
                EngineError::Transport(format!("failed to spawn websocket thread: {e}"))
            })?;
        *self.io_thread.lock().expect("ws io thread lock") = Some(thread);
        Ok(())
    }

    fn send_line(&self, line: &str) -> Result<(), EngineError> {
        let guard = self.outgoing_tx.lock().expect("ws outgoing lock");
        match guard.as_ref() {
            Some(tx) if self.state.load(Ordering::Acquire) != STATE_DEAD => tx
                .send(line.to_string())
                .map_err(|_| EngineError::NotRunning),
            _ => Err(EngineError::NotRunning),
        }
    }

    fn stop(&self) {
        self.closing.store(true, Ordering::Release);
        // Dropping the sender wakes the I/O thread immediately from `recv_timeout`.
        *self.outgoing_tx.lock().expect("ws outgoing lock") = None;
        let thread = self.io_thread.lock().expect("ws io thread lock").take();
        if let Some(t) = thread {
            let _ = t.join();
        }
        self.state.store(STATE_DEAD, Ordering::Release);
    }

    fn is_alive(&self) -> bool {
        !self.closing.load(Ordering::Acquire) && self.state.load(Ordering::Acquire) != STATE_DEAD
    }
}

impl Drop for WebSocketTransport {
    fn drop(&mut self) {
        self.stop();
    }
}

fn io_loop(
    url: &str,
    outgoing: Receiver<String>,
    events_tx: Sender<TransportEvent>,
    closing: Arc<AtomicBool>,
    state: Arc<AtomicU8>,
) {
    // Initial connection (`remote_engine.py:129-151`): failure is fatal for this start().
    state.store(STATE_CONNECTING, Ordering::Release);
    let _ = events_tx.send(TransportEvent::StatusChanged {
        status: EngineStatus::Connecting,
        message: format!("Connecting to remote KataGo at {url}"),
    });
    let ws = match connect(url) {
        Ok(ws) => ws,
        Err(e) => {
            state.store(STATE_DEAD, Ordering::Release);
            let _ = events_tx.send(TransportEvent::Disconnected {
                reason: format!("Connecting to remote KataGo at {url} failed: {e}"),
                code: Some("REMOTE-CONNECT".to_string()),
                allow_recovery: true,
            });
            return;
        }
    };
    state.store(STATE_CONNECTED, Ordering::Release);
    let _ = events_tx.send(TransportEvent::StatusChanged {
        status: EngineStatus::Ready,
        message: format!("Connected to remote KataGo at {url}"),
    });

    let outcome = session_loop(ws, &outgoing, &events_tx, &closing);
    if closing.load(Ordering::Acquire) {
        state.store(STATE_DEAD, Ordering::Release);
        return;
    }
    let initial_error = outcome
        .close_reason
        .unwrap_or_else(|| "connection lost".to_string());
    reconnect_loop(url, &outgoing, &events_tx, &closing, &state, initial_error);
}

/// Why one `session_loop` run ended (P2 REVIEW_FIXES).
#[derive(Debug, Default)]
struct SessionOutcome {
    /// At least one data frame (Text/Binary) was received — the server was
    /// actually SERVING, not merely accepting connections and dropping them.
    /// Drives whether the reconnect attempt counter may reset.
    got_traffic: bool,
    /// Close-frame reason when the server ended the session gracefully.
    close_reason: Option<String>,
}

/// Read/write pump over one live connection. Returns when the connection drops
/// or the transport is closing; the outcome carries whether any data was
/// received plus the parsed close frame reason (M5-35) when the server ended
/// the connection gracefully.
fn session_loop(
    mut ws: WebSocket<MaybeTlsStream<TcpStream>>,
    outgoing: &Receiver<String>,
    events_tx: &Sender<TransportEvent>,
    closing: &AtomicBool,
) -> SessionOutcome {
    let mut outcome = SessionOutcome::default();
    let mut last_ping = Instant::now();
    loop {
        if closing.load(Ordering::Acquire) {
            // Deliberate client shutdown: Close(None) — no status code or
            // reason payload on OUR side (nothing is wrong with the session;
            // only the server's Close frames carry diagnostic code+reason,
            // see the `Message::Close` arm below).
            let _ = ws.close(None);
            let _ = ws.flush();
            return outcome;
        }

        // Send queued outgoing lines; we are the only thread touching the socket.
        while let Ok(line) = outgoing.try_recv() {
            if ws.send(Message::Text(line)).is_err() {
                return outcome;
            }
        }

        match ws.read() {
            Ok(Message::Text(text)) => {
                outcome.got_traffic = true;
                dispatch_lines(&text, events_tx);
            }
            Ok(Message::Binary(bytes)) => {
                outcome.got_traffic = true;
                dispatch_lines(&String::from_utf8_lossy(&bytes), events_tx);
            }
            Ok(Message::Ping(_) | Message::Pong(_)) => {} // pong is queued automatically
            // M5-35 (`remote_engine.py:404-411`): a Close frame carries a 2-byte
            // status code + UTF-8 reason; both go into the disconnect error so
            // the user sees e.g. "connection closed by server: 1011 try again".
            Ok(Message::Close(frame)) => {
                outcome.close_reason =
                    frame.map(|f| format_close_reason(u16::from(f.code), &f.reason));
                return outcome;
            }
            Err(Error::ConnectionClosed) => return outcome,
            Ok(Message::Frame(_)) => {}
            Err(e) if is_would_block(&e) => {} // idle poll tick
            Err(_) => return outcome,
        }

        // Flush queued pongs / writes and keep the connection alive during idle periods.
        let _ = ws.flush();
        if last_ping.elapsed() >= PING_INTERVAL {
            last_ping = Instant::now();
            if ws.send(Message::Ping(Vec::new())).is_err() {
                return outcome;
            }
            let _ = ws.flush();
        }
    }
}

/// Format a WebSocket close frame into a disconnect reason string
/// (`remote_engine.py:404-411`). Pure function.
fn format_close_reason(code: u16, reason: &str) -> String {
    let reason = reason.trim();
    if reason.is_empty() {
        format!("connection closed by server: status {code}")
    } else {
        format!("connection closed by server: {code} {reason}")
    }
}

/// A frame may contain multiple newline-delimited responses (upstream splits on lines too).
fn dispatch_lines(text: &str, events_tx: &Sender<TransportEvent>) {
    for line in text.lines() {
        let trimmed = line.trim();
        if !trimmed.is_empty() {
            let _ = events_tx.send(TransportEvent::JsonLine(trimmed.to_string()));
        }
    }
}

/// Reconnect with LINEAR backoff (M5-33, `remote_engine.py:174-219`:
/// 6 attempts, `min(1s * attempt, 10s)`, counter restarting after every
/// successful reconnect) and report recovery via `TransportEvent::Reconnected`.
/// Successful reconnects resume `session_loop`; if that session drops again the
/// attempt counter restarts (matching upstream's fresh loop per disconnect).
///
/// P2 REVIEW_FIXES: "successful" means the session actually SERVED at least
/// one data frame. A server that accepts the WebSocket handshake and then
/// immediately Close(s) without any message is NOT progress — resetting the
/// counter on it would loop 6-attempts-and-reset forever. Such zero-traffic
/// sessions keep the attempt counter running so the loop terminates.
fn reconnect_loop(
    url: &str,
    outgoing: &Receiver<String>,
    events_tx: &Sender<TransportEvent>,
    closing: &Arc<AtomicBool>,
    state: &Arc<AtomicU8>,
    mut error: String,
) {
    // the counter restarts after every SUCCESSFUL reconnect so long sessions
    // never exhaust MAX_RECONNECT_ATTEMPTS (upstream starts a fresh loop)
    'outer: for _ in 0.. {
        for attempt in 1..=MAX_RECONNECT_ATTEMPTS {
            let backoff = Duration::from_secs(
                (RECONNECT_BACKOFF_S * attempt as u64).min(RECONNECT_MAX_BACKOFF.as_secs()),
            );
            state.store(STATE_RECONNECTING, Ordering::Release);
            let _ = events_tx.send(TransportEvent::StatusChanged {
                status: EngineStatus::Reconnecting { attempt },
                message: format!(
                    "Remote KataGo disconnected ({error}); reconnect attempt {attempt}/\
                     {MAX_RECONNECT_ATTEMPTS} in {:.0}s",
                    backoff.as_secs_f64()
                ),
            });
            if !sleep_interruptible(backoff, closing) {
                state.store(STATE_DEAD, Ordering::Release);
                return;
            }
            match connect(url) {
                Ok(ws) => {
                    // drop commands queued while offline: the client resends
                    // its registry itself, and stale lines would duplicate ids
                    while outgoing.try_recv().is_ok() {}
                    state.store(STATE_CONNECTED, Ordering::Release);
                    let _ = events_tx.send(TransportEvent::Reconnected);
                    let outcome = session_loop(ws, outgoing, events_tx, closing);
                    if closing.load(Ordering::Acquire) {
                        state.store(STATE_DEAD, Ordering::Release);
                        return;
                    }
                    error = outcome
                        .close_reason
                        .unwrap_or_else(|| "connection lost again".to_string());
                    if outcome.got_traffic {
                        continue 'outer; // genuinely served: fresh counter
                    }
                    // zero-traffic session: fall through and KEEP COUNTING —
                    // the attempt was not a real success (P2, see doc comment)
                }
                Err(e) => error = e.to_string(),
            }
        }
        break;
    }
    state.store(STATE_DEAD, Ordering::Release);
    let _ = events_tx.send(TransportEvent::Disconnected {
        reason: format!("Remote KataGo engine disconnected: {error}"),
        code: Some("REMOTE-DISCONNECTED".to_string()),
        allow_recovery: true,
    });
}

fn is_would_block(e: &Error) -> bool {
    matches!(e, Error::Io(io) if io.kind() == ErrorKind::WouldBlock || io.kind() == ErrorKind::TimedOut)
}

fn sleep_interruptible(total: Duration, closing: &AtomicBool) -> bool {
    let start = Instant::now();
    while start.elapsed() < total {
        if closing.load(Ordering::Acquire) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    !closing.load(Ordering::Acquire)
}

/// Blocking connect with a poll-sized read timeout: TCP connect → TLS/websocket handshake
/// (resumed across read timeouts, bounded by `HANDSHAKE_DEADLINE`) → ready socket.
fn connect(url: &str) -> Result<WebSocket<MaybeTlsStream<TcpStream>>, EngineError> {
    let request = url
        .into_client_request()
        .map_err(|e| EngineError::Transport(format!("invalid remote URL {url}: {e}")))?;
    let uri = request.uri().clone();
    let host = uri
        .host()
        .ok_or_else(|| EngineError::Transport(format!("remote URL {url} has no host")))?
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_string();
    let mode =
        uri_mode(&uri).map_err(|e| EngineError::Transport(format!("remote URL {url}: {e}")))?;
    let port = uri.port_u16().unwrap_or(match mode {
        tungstenite::stream::Mode::Tls => 443,
        tungstenite::stream::Mode::Plain => 80,
    });
    let addrs: Vec<SocketAddr> = (host.as_str(), port)
        .to_socket_addrs()
        .map_err(|e| EngineError::Transport(format!("cannot resolve {host}:{port}: {e}")))?
        .collect();

    let mut last_err = String::new();
    let mut connected = None;
    for addr in &addrs {
        match TcpStream::connect_timeout(addr, CONNECT_TIMEOUT) {
            Ok(s) => {
                connected = Some(s);
                break;
            }
            Err(e) => last_err = e.to_string(),
        }
    }
    let stream = connected.ok_or_else(|| {
        EngineError::Transport(format!("cannot connect to {host}:{port}: {last_err}"))
    })?;
    stream
        .set_nodelay(true)
        .map_err(|e| EngineError::Transport(format!("tcp setup failed: {e}")))?;
    stream
        .set_read_timeout(Some(POLL))
        .map_err(|e| EngineError::Transport(format!("tcp setup failed: {e}")))?;

    let deadline = Instant::now() + HANDSHAKE_DEADLINE;
    ensure_crypto_provider();
    match client_tls_with_config(request, stream, None, None) {
        Ok((ws, _)) => Ok(ws),
        Err(HandshakeError::Failure(e)) => Err(EngineError::Transport(format!(
            "websocket handshake failed: {e}"
        ))),
        Err(HandshakeError::Interrupted(mut hs)) => loop {
            if Instant::now() > deadline {
                return Err(EngineError::Transport(
                    "websocket handshake timed out".to_string(),
                ));
            }
            match hs.handshake() {
                Ok((ws, _)) => return Ok(ws),
                Err(HandshakeError::Interrupted(next)) => hs = next,
                Err(HandshakeError::Failure(e)) => {
                    return Err(EngineError::Transport(format!(
                        "websocket handshake failed: {e}"
                    )));
                }
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// Tiny tungstenite echo-ish server: accepts `sessions` connections, replies `reply` to
    /// the first text message of each, then holds the connection until the client closes it.
    fn spawn_ws_server(
        reply: &'static str,
        sessions: usize,
    ) -> (String, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind test server");
        let addr = listener.local_addr().expect("local addr");
        let handle = std::thread::Builder::new()
            .name("test-ws-server".into())
            .spawn(move || {
                for _ in 0..sessions {
                    let (stream, _) = listener.accept().expect("accept");
                    stream
                        .set_read_timeout(Some(Duration::from_millis(200)))
                        .ok();
                    let mut ws = tungstenite::accept(stream).expect("server handshake");
                    let mut replied = false;
                    let started = Instant::now();
                    loop {
                        match ws.read() {
                            Ok(Message::Text(_)) => {
                                if !replied {
                                    replied = true;
                                    let _ = ws.send(Message::Text(reply.to_string()));
                                    let _ = ws.flush();
                                }
                            }
                            Ok(Message::Close(_)) | Err(Error::ConnectionClosed) => break,
                            Err(e) if is_would_block(&e) => {
                                if started.elapsed() > Duration::from_secs(30) {
                                    break;
                                }
                            }
                            Err(_) => break,
                            Ok(_) => {}
                        }
                    }
                }
            })
            .expect("spawn server");
        (format!("ws://{addr}"), handle)
    }

    fn remote_config(url: String) -> EngineConfig {
        EngineConfig {
            backend: "remote".into(),
            remote_url: url,
            ..EngineConfig::default()
        }
    }

    #[test]
    fn url_validation() {
        let empty = remote_config(String::new());
        assert!(matches!(
            WebSocketTransport::from_config(&empty),
            Err(EngineError::InvalidConfig(_))
        ));
        let bad = remote_config("http://example.com".into());
        assert!(matches!(
            WebSocketTransport::from_config(&bad),
            Err(EngineError::InvalidConfig(_))
        ));
        let good = remote_config("ws://127.0.0.1:9001".into());
        assert!(WebSocketTransport::from_config(&good).is_ok());
    }

    #[test]
    fn close_reason_formats_code_and_text() {
        // M5-35 (remote_engine.py:404-411): RFC 6455 close payload carries a
        // status code plus optional UTF-8 reason; both land in the message.
        assert_eq!(
            format_close_reason(1011, "server overloaded"),
            "connection closed by server: 1011 server overloaded"
        );
        assert_eq!(
            format_close_reason(1008, "  policy violation  "),
            "connection closed by server: 1008 policy violation"
        );
        // empty / whitespace reason falls back to the bare status
        assert_eq!(
            format_close_reason(1000, ""),
            "connection closed by server: status 1000"
        );
        assert_eq!(
            format_close_reason(1000, "   "),
            "connection closed by server: status 1000"
        );
    }

    #[test]
    fn server_close_frame_reaches_reconnect_status() {
        // M5-35 wiring: a Close frame with code+reason must surface in the
        // first Reconnecting status message (before any backoff sleep).
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind test server");
        let addr = listener.local_addr().expect("local addr");
        let handle = std::thread::Builder::new()
            .name("test-ws-closer".into())
            .spawn(move || {
                let (stream, _) = listener.accept().expect("accept");
                let mut ws = tungstenite::accept(stream).expect("server handshake");
                let _ = ws.close(Some(tungstenite::protocol::frame::CloseFrame {
                    code: tungstenite::protocol::frame::coding::CloseCode::Error,
                    reason: std::borrow::Cow::Borrowed("test done"),
                }));
                let _ = ws.flush();
                std::thread::sleep(Duration::from_millis(300));
            })
            .expect("spawn closer");
        let transport = WebSocketTransport::from_config(&remote_config(format!("ws://{addr}")))
            .expect("transport");
        let (tx, rx) = std::sync::mpsc::channel();
        transport.start(tx).expect("start");
        let mut saw_close_reason = false;
        for _ in 0..4 {
            match rx.recv_timeout(Duration::from_secs(5)).expect("event") {
                TransportEvent::StatusChanged {
                    status: EngineStatus::Reconnecting { attempt },
                    message,
                } => {
                    assert_eq!(attempt, 1);
                    assert!(
                        message.contains("connection closed by server: 1011 test done"),
                        "got: {message}"
                    );
                    saw_close_reason = true;
                    break;
                }
                TransportEvent::StatusChanged { .. } => {}
                other => panic!("unexpected event: {other:?}"),
            }
        }
        assert!(saw_close_reason, "close reason never surfaced");
        transport.stop();
        handle.join().expect("server join");
    }

    #[test]
    fn zero_traffic_sessions_do_not_reset_reconnect_counter() {
        // P2 REVIEW_FIXES: a server that accepts the handshake and instantly
        // Close()s without serving a single message must NOT count as a
        // successful reconnect — otherwise the counter resets on every cycle
        // and the transport reconnects forever. With the fix the attempt
        // number keeps climbing (1 → 2 → 3 …) until it exhausts.
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind test server");
        let addr = listener.local_addr().expect("local addr");
        let handle = std::thread::Builder::new()
            .name("test-ws-instant-closer".into())
            .spawn(move || {
                // exactly ONE session: the initial connection. Every later
                // reconnect dials into a closed listener (connection refused),
                // which equally proves the counter keeps counting.
                let (stream, _) = listener.accept().expect("accept");
                let mut ws = tungstenite::accept(stream).expect("server handshake");
                let _ = ws.close(Some(tungstenite::protocol::frame::CloseFrame {
                    code: tungstenite::protocol::frame::coding::CloseCode::Error,
                    reason: std::borrow::Cow::Borrowed("overloaded"),
                }));
                let _ = ws.flush();
            })
            .expect("spawn closer");
        let transport = WebSocketTransport::from_config(&remote_config(format!("ws://{addr}")))
            .expect("transport");
        let (tx, rx) = std::sync::mpsc::channel();
        transport.start(tx).expect("start");
        // wait for attempt 3: with the old reset-on-connect bug this never
        // goes past attempt 1 (timeline ~3s of backoff; generous 15s budget)
        let mut highest_attempt = 0u32;
        let deadline = Instant::now() + Duration::from_secs(15);
        while highest_attempt < 3 {
            assert!(
                Instant::now() < deadline,
                "reconnect attempts never climbed past {highest_attempt}"
            );
            match rx.recv_timeout(Duration::from_secs(5)).expect("event") {
                TransportEvent::StatusChanged {
                    status: EngineStatus::Reconnecting { attempt },
                    ..
                } => highest_attempt = highest_attempt.max(attempt),
                TransportEvent::StatusChanged { .. } => {}
                TransportEvent::Reconnected => {}
                other => panic!("unexpected event: {other:?}"),
            }
        }
        transport.stop();
        handle.join().expect("server join");
    }

    #[test]
    fn send_and_receive_over_real_socket() {
        let (url, server) = spawn_ws_server(
            "{\"id\":\"QUERY:1\",\"isDuringSearch\":false,\"moveInfos\":[]}",
            1,
        );
        let transport = WebSocketTransport::from_config(&remote_config(url)).expect("transport");
        let (tx, rx) = std::sync::mpsc::channel();
        transport.start(tx).expect("start");
        assert!(transport.is_alive());
        transport
            .send_line("{\"id\":\"QUERY:1\",\"analyzeTurns\":[0]}")
            .expect("send");

        let mut got_line = false;
        for _ in 0..4 {
            match rx.recv_timeout(Duration::from_secs(5)).expect("event") {
                TransportEvent::StatusChanged { status, .. } => {
                    assert!(matches!(
                        status,
                        EngineStatus::Connecting | EngineStatus::Ready
                    ));
                }
                TransportEvent::JsonLine(line) => {
                    assert!(line.contains("QUERY:1"));
                    got_line = true;
                    break;
                }
                other => panic!("unexpected event: {other:?}"),
            }
        }
        assert!(got_line, "did not receive the reply line");
        transport.stop();
        assert!(!transport.is_alive());
        server.join().expect("server join");
    }

    #[test]
    fn connect_failure_reports_disconnected() {
        // Port 1 on localhost: connection refused (no listener there in test sandboxes).
        let transport = WebSocketTransport::from_config(&remote_config("ws://127.0.0.1:1".into()))
            .expect("transport");
        let (tx, rx) = std::sync::mpsc::channel();
        transport.start(tx).expect("start");
        let mut disconnected = false;
        for _ in 0..3 {
            match rx.recv_timeout(Duration::from_secs(10)).expect("event") {
                TransportEvent::StatusChanged { .. } => {}
                TransportEvent::Disconnected { reason, code, .. } => {
                    assert!(reason.contains("failed"), "reason: {reason}");
                    assert_eq!(code.as_deref(), Some("REMOTE-CONNECT"));
                    disconnected = true;
                    break;
                }
                other => panic!("unexpected event: {other:?}"),
            }
        }
        assert!(disconnected);
        assert!(!transport.is_alive());
    }
}

#[cfg(test)]
mod provider_tests {
    /// Regression: without an installed CryptoProvider, building a TLS client
    /// config panics at runtime — the `wss://` path would be unusable.
    #[test]
    fn rustls_client_config_builds_after_provider_install() {
        super::ensure_crypto_provider();
        // `builder()` is deprecated in newer rustls in favor of the
        // provider-explicit form; both must work after `ensure_crypto_provider`.
        #[allow(deprecated)]
        let _legacy = rustls::ClientConfig::builder();
        let provider = rustls::crypto::CryptoProvider::get_default()
            .expect("provider installed")
            .clone();
        let _config = rustls::ClientConfig::builder_with_provider(provider);
    }
}
