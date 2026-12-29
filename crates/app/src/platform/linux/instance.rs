// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! The resident Arke's socket (`instance.rs` has the protocol, `arke_platform::linux::instance`
//! the socket): the first Arke serves it on a thread; later launches connect, send one request
//! with the activation token they were started with, and read the reply. Call for call as the
//! Windows pipe (`platform/windows/pipe.rs`), with the same timeouts and fallbacks.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use arke_platform::linux::instance::{self as socket, Connection, Endpoint, Unreachable};
use parking_lot::Mutex;

use crate::instance::{
    ASKING_USER, Asked, CLIENT_TIMEOUT, QUITS_LATER, Quit, Reply, Request, SERVER_ACK_TIMEOUT,
    SendOutcome, decode, encode, process_exe, same_file,
};
use crate::picker::Asking;

/// This user's socket for this Arke (its settings' folder) on this display; `None`, logged,
/// when there is no private folder for it, and every launch then runs on its own.
fn endpoint() -> Option<Endpoint> {
    let settings = crate::platform::paths::settings_file();
    let config_dir = settings.as_deref().and_then(Path::parent);
    match Endpoint::for_user(cfg!(debug_assertions), config_dir) {
        Ok(endpoint) => Some(endpoint),
        Err(err) => {
            log::warn!("no folder for the resident Arke's socket: {err}");
            None
        }
    }
}

/// The activation token this process was started with: `XDG_ACTIVATION_TOKEN` (Wayland), else
/// `DESKTOP_STARTUP_ID` (X11 startup notification). Passed on with the request, so the window
/// the resident Arke opens for it may take the focus, as the launcher meant this process's to.
/// Left in the environment: when the handover fails, this process opens its window with it.
fn own_activation_token() -> Option<String> {
    ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"]
        .into_iter()
        .filter_map(|name| std::env::var(name).ok())
        .find(|token| !token.is_empty())
}

/// The token the request being handled came with, until the UI thread gives it to GPUI
/// ([`apply_activation_token`]). Requests are served one at a time, so it is that request's.
static ACTIVATION_TOKEN: Mutex<Option<String>> = Mutex::new(None);

/// The activation token of the request being handled, for a window that opens later than its
/// handling takes.
pub(crate) fn take_activation_token() -> Option<String> {
    ACTIVATION_TOKEN.lock().take()
}

/// Gives GPUI the activation token the request being handled came with, for the window it opens
/// or brings to the front to take the focus (Wayland's xdg-activation).
pub(crate) fn apply_activation_token(cx: &mut gpui::App) {
    if let Some(token) = take_activation_token() {
        cx.set_activation_token(token);
    }
}

/// Holding it makes this process the resident one.
pub(crate) struct Listener(socket::Listener);

/// Whether a resident process runs (its socket is served).
pub(crate) fn resident_exists() -> bool {
    endpoint().is_some_and(|endpoint| endpoint.exists())
}

/// Try to become the resident process. Returns `None` if another one already is.
pub(crate) fn listen() -> Option<Listener> {
    listen_at(&endpoint()?)
}

fn listen_at(endpoint: &Endpoint) -> Option<Listener> {
    match endpoint.listen() {
        Ok(listener) => listener.map(Listener),
        Err(err) => {
            log::warn!(
                "cannot serve the resident socket {}: {err}",
                endpoint.socket().display()
            );
            None
        }
    }
}

/// Handle requests on a background thread. `handler` returns `true` when handled (e.g. the window
/// opened), or the reply to an API request.
pub(crate) fn serve<R: Into<Reply>>(
    listener: Listener,
    handler: impl Fn(Request) -> R + Send + 'static,
) {
    let spawned = std::thread::Builder::new()
        .name("arke-instance".into())
        .spawn(move || {
            let Listener(listener) = listener;
            loop {
                match listener.accept() {
                    Ok(connection) => handle_connection(connection, &handler),
                    Err(err) => {
                        log::warn!("resident socket accept failed: {err}");
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }
            }
        });
    if let Err(err) = spawned {
        log::error!("cannot start resident service thread: {err}");
    }
}

fn handle_connection<R: Into<Reply>>(mut connection: Connection, handler: &impl Fn(Request) -> R) {
    let reply = match connection.read_request() {
        // A check whether the socket is served, or a `--quit` that found another copy here.
        Ok(None) => return,
        Err(err) => {
            log::warn!("resident socket read failed: {err}");
            Reply::Status(false)
        }
        Ok(Some(incoming)) => {
            if let Some(request) = decode(&incoming.message) {
                *ACTIVATION_TOKEN.lock() = incoming.token;
                handler(request).into()
            } else {
                log::warn!(
                    "resident socket got an unparsable message ({} bytes)",
                    incoming.message.len()
                );
                Reply::Status(false)
            }
        }
    };
    let bytes = match reply {
        Reply::Status(status) => vec![u8::from(status)],
        Reply::Data(data) => data,
        Reply::Later(asking) => return wait_for_user(connection, asking),
    };
    // Logged only: a client that gets no reply opens its own window, and there is no one else to
    // tell.
    if let Err(err) = connection.reply(&bytes) {
        log::debug!("resident socket reply failed: {err}");
    }
}

/// Answers a request the user answers, on a thread of its own. The client hanging up first (it was
/// ended, or its user pressed Ctrl+C) takes the window away.
fn wait_for_user(mut connection: Connection, asking: Asking) {
    let Asking {
        accepted,
        answers,
        wanted,
    } = asking;
    let spawned = std::thread::Builder::new()
        .name("arke-instance-pick".into())
        .spawn(move || {
            let told = accepted.recv_timeout(SERVER_ACK_TIMEOUT).is_ok()
                && connection.reply(&[ASKING_USER]).is_ok();
            let watched = connection.hang_up_watch();
            let Some(watched) = watched.ok().filter(|_| told) else {
                // Nobody waits, or could be told: `wanted` goes, and the window with it.
                return;
            };
            let watching = std::thread::Builder::new()
                .name("arke-instance-gone".into())
                .spawn(move || {
                    watched.wait();
                    drop(wanted);
                });
            if let Err(err) = watching {
                log::warn!("cannot watch who asked for files: {err}");
                return;
            }
            if let Ok((outcome, _on_the_way)) = answers.recv()
                && let Err(err) = connection.reply(&crate::api::pick_reply(&outcome))
            {
                log::debug!("nobody took the files chosen: {err}");
            }
            // The watching thread ends with the connection.
            connection.hang_up();
        });
    if let Err(err) = spawned {
        log::error!("cannot start a thread to wait for the user: {err}");
    }
}

/// Hand the request to the resident process. The exchange runs on a helper thread and the main
/// thread waits at most `timeout`; if the resident process hangs, the helper is abandoned and this
/// process opens its own window.
pub(crate) fn send(req: &Request, timeout: Duration) -> SendOutcome {
    match endpoint() {
        Some(endpoint) => send_to(endpoint, req, own_activation_token(), timeout),
        None => SendOutcome::NoServer,
    }
}

/// [`send`] with the activation token `token` instead of this process's own: a request made for
/// another program (the file manager's bus calls, `takeover.rs`) goes with that program's.
pub(crate) fn send_with_token(
    req: &Request,
    token: Option<String>,
    timeout: Duration,
) -> SendOutcome {
    match endpoint() {
        Some(endpoint) => send_to(endpoint, req, token, timeout),
        None => SendOutcome::NoServer,
    }
}

fn send_to(
    endpoint: Endpoint,
    req: &Request,
    token: Option<String>,
    timeout: Duration,
) -> SendOutcome {
    let message = encode(req);
    let (tx, rx) = flume::bounded(1);
    let spawned = std::thread::Builder::new()
        .name("arke-instance-client".into())
        .spawn(move || {
            let _ = tx.send(exchange(&endpoint, token.as_deref(), &message));
        });
    if spawned.is_err() {
        return SendOutcome::Failed;
    }
    rx.recv_timeout(timeout).unwrap_or(SendOutcome::Failed)
}

fn exchange(endpoint: &Endpoint, token: Option<&str>, message: &[u8]) -> SendOutcome {
    match connect(endpoint) {
        Ok(mut connection) => match talk_for_status(&mut connection, token, message) {
            Some(1) => SendOutcome::Delivered,
            _ => SendOutcome::Failed,
        },
        Err(outcome) => outcome,
    }
}

/// Connects to the resident process, as [`SendOutcome`] says when it can't.
fn connect(endpoint: &Endpoint) -> Result<Connection, SendOutcome> {
    endpoint.connect().map_err(|unreachable| match unreachable {
        Unreachable::NoServer => SendOutcome::NoServer,
        Unreachable::Failed(err) => {
            log::warn!("resident socket connect failed: {err}");
            SendOutcome::Failed
        }
    })
}

/// Sends one request on a connection and reads the status byte that answers it; `None` when
/// there was none.
fn talk_for_status(connection: &mut Connection, token: Option<&str>, message: &[u8]) -> Option<u8> {
    connection.send_request(token, message).ok()?;
    match connection.read_reply().ok()?.as_slice() {
        [status] => Some(*status),
        _ => None,
    }
}

/// Sends an integration API request (`arke --api <json>`) to the resident process and waits at
/// most `timeout` for its reply, on a helper thread like [`send`]. A request the user answers has
/// that long to be accepted, and then no limit.
pub(crate) fn ask(json: &str, timeout: Duration) -> Asked {
    match endpoint() {
        Some(endpoint) => ask_at(endpoint, json, own_activation_token(), timeout),
        None => Asked::NoServer,
    }
}

fn ask_at(endpoint: Endpoint, json: &str, token: Option<String>, timeout: Duration) -> Asked {
    let message = encode(&Request::Api(json.to_owned()));
    let (tx, rx) = flume::bounded(1);
    let spawned = std::thread::Builder::new()
        .name("arke-instance-api".into())
        .spawn(move || {
            let asked = match connect(&endpoint) {
                Ok(mut connection) => {
                    let accepted = || drop(tx.send(None));
                    talk_for_reply(&mut connection, token.as_deref(), &message, accepted)
                }
                Err(SendOutcome::NoServer) => Asked::NoServer,
                Err(_) => Asked::Failed,
            };
            let _ = tx.send(Some(asked));
        });
    if spawned.is_err() {
        return Asked::Failed;
    }
    match rx.recv_timeout(timeout) {
        Ok(Some(asked)) => asked,
        // Accepted: now it's up to the user.
        Ok(None) => rx.recv().ok().flatten().unwrap_or(Asked::Failed),
        Err(_) => Asked::Failed,
    }
}

/// Sends one request on a connection and reads a reply of any length. Calls `accepted` when the
/// user answers it.
fn talk_for_reply(
    connection: &mut Connection,
    token: Option<&str>,
    message: &[u8],
    accepted: impl FnOnce(),
) -> Asked {
    if connection.send_request(token, message).is_err() {
        return Asked::Failed;
    }
    let mut reply = connection.read_reply();
    if reply.as_ref().is_ok_and(|reply| *reply == [ASKING_USER]) {
        accepted();
        reply = connection
            .wait_without_limit()
            .and_then(|()| connection.read_reply());
    }
    match reply {
        // A single status byte: no API reply, as from an Arke that can't read API requests.
        Ok(reply) if reply.len() > 1 => Asked::Replied(reply),
        _ => Asked::Failed,
    }
}

/// Asks the resident Arke to quit and waits up to `timeout` for it to be gone (`--quit`), but only
/// when it runs `exe`: the socket is per user and settings folder, and another copy of Arke may
/// share them. While file operations run in it, it waits as long as they take: stopping them
/// would leave broken files (#1078).
pub(crate) fn quit_resident_of(exe: &Path, timeout: Duration) -> Quit {
    match endpoint() {
        Some(endpoint) => quit_at(&endpoint, exe, timeout),
        None => Quit::Gone,
    }
}

/// What the resident process [`quit_at`] asks is, or answered.
enum Answer {
    /// It runs this other exe.
    Other(PathBuf),
    /// It quits once its file operations are done; its process id.
    Later(u32),
    /// Anything else.
    Plain,
}

fn quit_at(endpoint: &Endpoint, exe: &Path, timeout: Duration) -> Quit {
    if !endpoint.exists() {
        return Quit::Gone;
    }
    let (tx, rx) = flume::bounded(1);
    let (asked, exe) = (endpoint.clone(), exe.to_path_buf());
    let spawned = std::thread::Builder::new()
        .name("arke-instance-quit".into())
        .spawn(move || {
            let Ok(mut connection) = connect(&asked) else {
                let _ = tx.send(Answer::Plain);
                return;
            };
            let server = connection.peer_pid();
            let other = server
                .and_then(process_exe)
                .filter(|server| !same_file(server, &exe));
            // Hanging up without a request: the other copy ignores it.
            let answer = match (other, server) {
                (Some(other), _) => Answer::Other(other),
                (None, server) => {
                    match (
                        talk_for_status(&mut connection, None, &encode(&Request::Quit)),
                        server,
                    ) {
                        (Some(QUITS_LATER), Some(pid)) => Answer::Later(pid),
                        _ => Answer::Plain,
                    }
                }
            };
            let _ = tx.send(answer);
        });
    if spawned.is_err() {
        return Quit::StillRunning;
    }
    let mut finishing = None;
    match rx.recv_timeout(CLIENT_TIMEOUT) {
        Ok(Answer::Other(other)) => return Quit::OtherCopy(other),
        Ok(Answer::Later(pid)) => finishing = Some(pid),
        Ok(Answer::Plain) | Err(_) => {}
    }
    let deadline = Instant::now() + timeout;
    // Only while that process is there: another Arke may take the socket over right after it.
    while Instant::now() < deadline || finishing.is_some_and(socket::process_running) {
        if !endpoint.exists() {
            // The socket stops being served as the process exits; give it a moment to finish.
            std::thread::sleep(Duration::from_millis(300));
            return Quit::Gone;
        }
        // The answer may come after `CLIENT_TIMEOUT`.
        if let Ok(Answer::Later(pid)) = rx.try_recv() {
            finishing = Some(pid);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Quit::StillRunning
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use crate::instance::OpenRequest;
    use crate::picker;

    /// Each test uses its own socket in a temp folder so it never touches a running Arke.
    fn test_endpoint(dir: &tempfile::TempDir, tag: &str) -> Endpoint {
        Endpoint::in_dir(dir.path(), &format!("arke-test.{tag}"))
    }

    fn open_req(ms: u64) -> Request {
        Request::Open(OpenRequest {
            // Non-ASCII on purpose: paths must survive the socket intact.
            path: Some(PathBuf::from("/home/測試")),
            bench: None,
            bench_out: None,
            launched_unix_ms: ms,
            page: None,
            new_window: false,
            from_handler: false,
        })
    }

    #[test]
    fn single_instance_and_delivery() {
        let dir = tempfile::tempdir().unwrap();
        let endpoint = test_endpoint(&dir, "deliver");
        let wait = Duration::from_secs(2);
        assert_eq!(
            send_to(endpoint.clone(), &open_req(1), None, wait),
            SendOutcome::NoServer
        );
        let listener = listen_at(&endpoint).unwrap();
        // With a resident process present, a second one can't become resident.
        assert!(listen_at(&endpoint).is_none());

        let (tx, rx) = flume::unbounded();
        serve(listener, move |req| {
            let _ = tx.send(req);
            true
        });
        // Send several times: the socket must still be served after each handled connection.
        for ms in 1..=5 {
            assert_eq!(
                send_to(endpoint.clone(), &open_req(ms), None, wait),
                SendOutcome::Delivered
            );
            assert_eq!(
                rx.recv_timeout(Duration::from_secs(1)).unwrap(),
                open_req(ms)
            );
        }
        assert!(listen_at(&endpoint).is_none());
    }

    /// The program's end of a `pick` and Arke's, on a socket of their own: what the UI thread
    /// would get comes out of the receiver.
    fn serve_picks(endpoint: &Endpoint) -> flume::Receiver<(picker::Reply, flume::Receiver<()>)> {
        let (tx, asked) = flume::unbounded();
        serve(listen_at(endpoint).unwrap(), move |req| {
            let Request::Api(json) = req else {
                return Reply::Status(true);
            };
            if json == "{}" {
                return Reply::Data(b"{\"v\":1}".to_vec());
            }
            let (reply, answers) = picker::Reply::new();
            let (wanted, gone) = flume::bounded(1);
            let (has_it, accepted) = flume::bounded(1);
            if json != "hung" {
                has_it.send(()).unwrap();
            }
            tx.send((reply, gone)).unwrap();
            Reply::Later(Asking {
                accepted,
                answers,
                wanted,
            })
        });
        asked
    }

    #[test]
    fn a_request_the_user_answers_waits_past_the_limit_and_holds_no_one_up() {
        let dir = tempfile::tempdir().unwrap();
        let endpoint = test_endpoint(&dir, "pick");
        let asked = serve_picks(&endpoint);
        let limit = Duration::from_millis(300);
        let ask = |json: &'static str| {
            let endpoint = endpoint.clone();
            std::thread::spawn(move || ask_at(endpoint, json, None, limit))
        };
        let (first, first_window) = {
            let first = ask("first");
            (first, asked.recv().unwrap())
        };
        let second = ask("second");
        let (second_reply, _gone) = asked.recv().unwrap();
        // Others are answered meanwhile.
        let wait = Duration::from_secs(5);
        assert_eq!(
            ask_at(endpoint.clone(), "{}", None, wait),
            Asked::Replied(b"{\"v\":1}".to_vec())
        );
        assert_eq!(
            send_to(endpoint, &open_req(1), None, wait),
            SendOutcome::Delivered
        );
        std::thread::sleep(limit * 2);
        assert!(!first.is_finished());
        // The second one ends first; a reply dropped is a cancelled one.
        drop(second_reply);
        let cancelled = crate::api::pick_reply(&picker::Outcome::Cancelled);
        assert_eq!(second.join().unwrap(), Asked::Replied(cancelled.clone()));
        assert!(!first.is_finished());
        drop(first_window);
        assert_eq!(first.join().unwrap(), Asked::Replied(cancelled));
    }

    #[test]
    fn hanging_up_takes_the_window_away() {
        let dir = tempfile::tempdir().unwrap();
        let endpoint = test_endpoint(&dir, "hangup");
        let asked = serve_picks(&endpoint);
        let mut client = connect(&endpoint).ok().unwrap();
        let message = encode(&Request::Api("pick".into()));
        client.send_request(None, &message).unwrap();
        assert_eq!(client.read_reply().unwrap(), [ASKING_USER]);
        let (_reply, gone) = asked.recv().unwrap();
        assert!(!gone.is_disconnected());
        drop(client);
        assert!(gone.recv_timeout(Duration::from_secs(5)).is_err());
        assert!(gone.is_disconnected());
    }

    /// The UI thread never takes it: the caller hears so in time instead of waiting for ever.
    #[test]
    fn an_arke_that_hangs_is_given_up() {
        let dir = tempfile::tempdir().unwrap();
        let endpoint = test_endpoint(&dir, "hung");
        let asked = serve_picks(&endpoint);
        let limit = Duration::from_millis(200);
        assert_eq!(ask_at(endpoint, "hung", None, limit), Asked::Failed);
        drop(asked);
    }

    /// `--quit` from one copy of Arke leaves another copy's resident process running.
    #[test]
    fn quit_only_asks_the_same_exe() {
        let dir = tempfile::tempdir().unwrap();
        let endpoint = test_endpoint(&dir, "quit");
        let (tx, rx) = flume::unbounded();
        serve(listen_at(&endpoint).unwrap(), move |req| {
            let _ = tx.send(req);
            true
        });
        // The resident process is this test binary.
        let me = std::env::current_exe().unwrap();
        let other = Path::new("/opt/arke/arke");
        match quit_at(&endpoint, other, Duration::from_millis(100)) {
            Quit::OtherCopy(exe) => assert!(same_file(&exe, &me), "{}", exe.display()),
            outcome => panic!("expected another copy, got {outcome:?}"),
        }
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
        // Its own exe is asked; this server only records the request and keeps running.
        assert_eq!(
            quit_at(&endpoint, &me, Duration::from_millis(100)),
            Quit::StillRunning
        );
        // `quit_at` stops waiting for its thread after `CLIENT_TIMEOUT`; on a busy CI runner the
        // request can still be on its way then.
        assert_eq!(rx.recv_timeout(CLIENT_TIMEOUT).unwrap(), Request::Quit);
    }

    /// An Arke that finishes its file operations first is waited for past the timeout (#1078).
    #[test]
    fn quit_waits_for_file_operations() {
        let dir = tempfile::tempdir().unwrap();
        let endpoint = test_endpoint(&dir, "quit-later");
        serve(listen_at(&endpoint).unwrap(), |_| {
            Reply::Data(vec![QUITS_LATER])
        });
        let (tx, rx) = flume::bounded(1);
        std::thread::spawn(move || {
            let me = std::env::current_exe().unwrap();
            let _ = tx.send(quit_at(&endpoint, &me, Duration::from_millis(10)));
        });
        // Longer than the wait for the answer, for a busy CI runner.
        assert!(
            rx.recv_timeout(CLIENT_TIMEOUT + Duration::from_secs(1))
                .is_err(),
            "still waiting"
        );
    }

    #[test]
    fn rejection_and_hang_fall_back() {
        let dir = tempfile::tempdir().unwrap();
        let endpoint = test_endpoint(&dir, "hang");
        let listener = listen_at(&endpoint).unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = calls;
        serve(listener, move |_| {
            // First reports failure, second simulates a hung resident process.
            if seen.fetch_add(1, Ordering::SeqCst) == 0 {
                false
            } else {
                std::thread::sleep(Duration::from_secs(5));
                true
            }
        });
        assert_eq!(
            send_to(endpoint.clone(), &open_req(1), None, Duration::from_secs(2)),
            SendOutcome::Failed
        );
        let started = Instant::now();
        assert_eq!(
            send_to(endpoint, &open_req(2), None, Duration::from_millis(300)),
            SendOutcome::Failed
        );
        // The sender doesn't hang with it.
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    /// The resident process's reply to an API request comes back whole, however long.
    #[test]
    fn api_replies_come_back_whole() {
        let dir = tempfile::tempdir().unwrap();
        let endpoint = test_endpoint(&dir, "api");
        assert_eq!(
            ask_at(endpoint.clone(), "{}", None, Duration::from_secs(2)),
            Asked::NoServer
        );
        let long = "x".repeat(300 * 1024);
        let reply = format!(r#"{{"v":1,"long":"{long}"}}"#);
        let expected = reply.clone().into_bytes();
        serve(listen_at(&endpoint).unwrap(), move |req| match req {
            Request::Api(json) if json == "{}" => Reply::Data(reply.clone().into_bytes()),
            _ => Reply::Status(false),
        });
        assert_eq!(
            ask_at(endpoint.clone(), "{}", None, Duration::from_secs(5)),
            Asked::Replied(expected)
        );
        // Other kinds still get their status byte.
        assert_eq!(
            send_to(endpoint, &Request::Quit, None, Duration::from_secs(2)),
            SendOutcome::Failed
        );
    }

    /// A socket a crashed Arke left behind is no resident: the next launch takes over.
    #[test]
    fn a_stale_socket_is_taken_over() {
        let dir = tempfile::tempdir().unwrap();
        let endpoint = test_endpoint(&dir, "stale");
        drop(std::os::unix::net::UnixListener::bind(endpoint.socket()).unwrap());
        assert_eq!(
            send_to(endpoint.clone(), &open_req(1), None, Duration::from_secs(2)),
            SendOutcome::NoServer
        );
        assert_eq!(
            quit_at(&endpoint, Path::new("/x/arke"), Duration::from_millis(10)),
            Quit::Gone,
            "nothing to quit"
        );
        let listener = listen_at(&endpoint).unwrap();
        serve(listener, |_| true);
        assert_eq!(
            send_to(endpoint, &open_req(2), None, Duration::from_secs(2)),
            SendOutcome::Delivered
        );
    }
}
