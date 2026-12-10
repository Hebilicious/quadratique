//! One test per row of the state table in docs/decisions/0004-a-socket-for-commands-and-a-token-for-the-browser.md,
//! §2: what `server status`, a command that needs the server ("find"), `server stop`, `server start` and
//! `server start --foreground` do in each state. Only `server start` starts a server: a command that finds none fails.
//! Fake servers on the socket's name, and a lock the test holds, make each state; a [`Watch`] on the home tells the
//! test when a command has looked at the home, so no test sleeps to wait for a state.
//!
//! One row has its test elsewhere: two starters at once (`server_life.rs`,
//! `server_starts_that_run_together_in_a_fresh_home_share_one_server_and_one_says_it_started_it`).

use std::fs::{File, TryLockError};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc};

use serde_json::{Value, json};

use crate::support::{
    HANG_GUARD, Home, Process, Run, Step, Watch, await_exit, free, outside, stop_listening,
    typed_failure,
};

const UNAVAILABLE: i32 = 4;
const NO_SERVER: &str =
    "No Quadratique server runs. Run `quadratique server start`, then run this command again.";
const GENERATION: &str = "0123456789abcdef0123456789abcdef";
const FAKE_PID: u32 = 4242;

fn run(home: &Home, args: &[&str]) -> Run {
    home.quadratique(outside().path()).args(args).run()
}

fn spawn(home: &Home, args: &[&str]) -> Process {
    home.quadratique(outside().path()).args(args).spawn()
}

fn status(home: &Home) -> Value {
    run(home, &["server", "status"]).ok()
}

fn message(refused: &Run) -> String {
    let failure: Value = serde_json::from_str(refused.stderr.lines().last().unwrap_or_default())
        .unwrap_or_else(|error| panic!("standard error is not JSON ({error}): {refused:?}"));
    failure["message"].as_str().unwrap_or_default().to_owned()
}

fn hold_the_home(home: &Home) -> File {
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(home.path().join("server.lock"))
        .expect("the home's lock file");
    lock.lock().expect("a server of the home holds its lock");
    lock
}

fn start_lock_is_free(home: &Home) -> bool {
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(home.path().join("start.lock"))
        .expect("the start lock");
    !matches!(lock.try_lock(), Err(TryLockError::WouldBlock))
}

fn database_of(home: &Home) -> PathBuf {
    home.path()
        .canonicalize()
        .expect("a real path")
        .join("workspace.sqlite")
}

fn identity(home: &Home, interface: &str, control: u32, controls: &[u32]) -> Value {
    json!({
        "pid": FAKE_PID,
        "database": database_of(home),
        "interface": interface,
        "schema": 1,
        "generation": GENERATION,
        "control": control,
        "controls": controls,
        "started": "foreground",
    })
}

fn this_build(home: &Home) -> Value {
    identity(home, &quadratique_server::app::interface(), 2, &[2])
}

/// A server of this build started with `--ui 9`.
fn this_build_with_a_web_app(home: &Home) -> Value {
    let mut identity = this_build(home);
    identity["web"] = json!("http://127.0.0.1:9/");
    identity
}

fn another_build(home: &Home) -> Value {
    identity(home, "fnv1a64:0000000000000000", 2, &[2])
}

/// A socket of this account with mode 0600 at the home's socket name.
fn fake_socket(home: &Home) -> UnixListener {
    let path = home.path().join("server.sock");
    let listener = UnixListener::bind(&path).expect("a fake server's socket");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("mode 0600");
    listener
}

fn http(status: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    )
}

/// What a [`Fake`] does with a stop of its own generation.
enum OnStop {
    /// Answers `202`, stops listening and lets go of the home's lock, as a real server does once it has shut down.
    Release,
    /// Reads the whole request, stops listening, lets go of the lock, then closes the connection without an answer: a
    /// server that carried out the stop and lost its answer.
    LoseAnswer,
    /// Answers `202` and stops listening, then keeps the lock until the test sends on the channel.
    HoldUntil(mpsc::Receiver<()>),
    /// Answers with this status, as a build between the socket and the stop request does with `405`, and keeps serving.
    Answer(&'static str),
}

/// A fake server on the socket: it answers `GET /server` with `answer`, a stop of the generation in `answer` as
/// [`OnStop`] says, and a stop of another generation with `409`. It records the first line of each request, and says
/// on `posted` when a stop request has arrived.
struct Fake {
    requests: Arc<Mutex<Vec<String>>>,
    posted: mpsc::Receiver<()>,
}

impl Fake {
    fn start(listener: UnixListener, answer: String, lock: Option<File>) -> Fake {
        Fake::start_with(listener, answer, lock, OnStop::Release)
    }

    fn start_with(
        listener: UnixListener,
        answer: String,
        mut lock: Option<File>,
        on_stop: OnStop,
    ) -> Fake {
        let generation = answer
            .split_once("\r\n\r\n")
            .and_then(|(_, body)| serde_json::from_str::<Value>(body).ok())
            .and_then(|identity| identity["generation"].as_str().map(str::to_owned))
            .unwrap_or_else(|| GENERATION.to_owned());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&requests);
        let (post, posted) = mpsc::channel();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { return };
                let (first, body) = read_request(&stream);
                recorded
                    .lock()
                    .expect("the request log")
                    .push(first.clone());
                let mut stream = stream;
                if first.starts_with("POST /server/pair ") {
                    // As a server answers `server pair`: the address of its web app, and a link with a code.
                    let paired = json!({
                        "url": "http://127.0.0.1:9/",
                        "link": "http://127.0.0.1:9/#pair=code",
                        "file": null,
                    });
                    let _ = stream.write_all(http("200 OK", &paired.to_string()).as_bytes());
                    continue;
                }
                if !first.starts_with("POST /server/stop ") {
                    let _ = stream.write_all(answer.as_bytes());
                    continue;
                }
                let _ = post.send(());
                let asked: Value = serde_json::from_str(&body).unwrap_or_default();
                let named = json!({ "generation": generation }).to_string();
                if asked["generation"] != generation.as_str() {
                    let _ = stream.write_all(http("409 Conflict", &named).as_bytes());
                    continue;
                }
                if let OnStop::Answer(status) = on_stop {
                    let _ = stream.write_all(http(status, "").as_bytes());
                    continue;
                }
                if matches!(on_stop, OnStop::LoseAnswer) {
                    // The home is free before the client reads the end of its connection, so the client sees it free.
                    stop_listening(listener);
                    if let Some(lock) = lock.take() {
                        free(lock);
                    }
                    drop(stream);
                    return;
                }
                let _ = stream.write_all(http("202 Accepted", &named).as_bytes());
                drop(stream);
                stop_listening(listener);
                if let OnStop::HoldUntil(release) = on_stop {
                    let _ = release.recv();
                }
                if let Some(lock) = lock.take() {
                    free(lock);
                }
                return;
            }
        });
        Fake { requests, posted }
    }

    fn requests(&self) -> Vec<String> {
        self.requests.lock().expect("the request log").clone()
    }

    /// Returns once a stop request has reached the fake.
    fn await_stop_request(&self) {
        self.posted
            .recv_timeout(HANG_GUARD)
            .expect("a stop request within the hang guard");
    }
}

fn read_request(stream: &UnixStream) -> (String, String) {
    let mut reader = BufReader::new(stream);
    let mut first = String::new();
    let _ = reader.read_line(&mut first);
    let mut length = 0;
    let mut line = String::new();
    while reader.read_line(&mut line).is_ok_and(|read| read > 2) {
        if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = value.trim().parse().unwrap_or(0);
        }
        line.clear();
    }
    let mut body = vec![0; length];
    let _ = reader.read_exact(&mut body);
    (
        first.trim().to_owned(),
        String::from_utf8_lossy(&body).into_owned(),
    )
}

/// Nothing was spawned and no start was reserved: no log, no start lock, no server process.
fn nothing_started(home: &Home) {
    assert!(
        !home.path().join("server.log").exists(),
        "a server was spawned"
    );
    assert!(
        !home.path().join("start.lock").exists(),
        "the start lock was taken"
    );
    assert!(home.servers().is_empty());
}

/// Waits until the server that `process` runs answers on the home's socket, then returns its pid.
fn served_by(home: &Home, process: &mut Process) -> u32 {
    let pid = process.id();
    home.await_served_by(pid);
    pid
}

/// A command that finds no server fails, names `server start`, and starts nothing.
fn finds_no_server(home: &Home) {
    let refused = run(home, &["project", "list"]);
    assert_eq!(refused.code, UNAVAILABLE, "{refused:?}");
    assert_eq!(message(&refused), NO_SERVER, "{refused:?}");
}

fn tag(refused: &Run) -> Value {
    typed_failure(refused)["_tag"].clone()
}

fn stop_real(home: &Home, pid: u32) {
    let stopped = run(home, &["server", "stop"]).ok();
    assert_eq!(stopped["stopped"], true, "{stopped}");
    assert_eq!(stopped["pid"], pid, "{stopped}");
    await_exit(pid);
}

#[test]
fn row_no_socket_and_a_free_lock_is_not_running_a_command_fails_and_server_start_serves() {
    let home = Home::new();
    let free = status(&home);
    assert_eq!(
        (&free["running"], &free["start"]),
        (&json!(false), &json!("quadratique server start")),
        "{free}"
    );
    let stopped = run(&home, &["server", "stop"]).ok();
    assert_eq!(stopped["stopped"], false, "{stopped}");
    assert!(
        !home.path().join("start.lock").exists(),
        "a stop of a free home reserved a start"
    );
    finds_no_server(&home);
    nothing_started(&home);

    let mut foreground = spawn(&home, &["server", "start", "--foreground"]);
    let pid = served_by(&home, &mut foreground);
    let serving = status(&home);
    assert_eq!(
        (&serving["running"], &serving["pid"], &serving["started"]),
        (&json!(true), &json!(pid), &json!("foreground")),
        "{serving}"
    );
    stop_real(&home, pid);
    assert_eq!(foreground.finish().ok()["stopped"], true);

    let started = run(&home, &["server", "start"]).ok();
    let in_the_background = status(&home);
    assert_eq!(
        (&in_the_background["pid"], &in_the_background["started"]),
        (&started["pid"], &json!("background")),
        "{in_the_background}"
    );
}

#[test]
fn row_a_stale_socket_and_a_free_lock_is_not_running_and_the_next_server_replaces_the_file() {
    let home = Home::new();
    let socket = home.path().join("server.sock");
    stop_listening(fake_socket(&home));
    let refused = UnixStream::connect(&socket);
    assert_eq!(
        refused.as_ref().err().map(std::io::Error::kind),
        Some(std::io::ErrorKind::ConnectionRefused),
        "{refused:?}"
    );
    assert_eq!(status(&home)["running"], false);
    assert_eq!(run(&home, &["server", "stop"]).ok()["stopped"], false);
    finds_no_server(&home);
    assert!(home.servers().is_empty());

    run(&home, &["server", "start"]).ok();

    // A file system may give the new socket the inode number of the stale one, so the proof of the replacement is
    // that the name now reaches a listener.
    UnixStream::connect(&socket).expect("the new server's socket accepts");
    let serving = status(&home);
    assert_eq!(serving["running"], true, "{serving}");
    let pid = serving["pid"].as_u64().expect("a pid") as u32;
    stop_real(&home, pid);

    stop_listening(fake_socket(&home));
    let mut foreground = spawn(&home, &["server", "start", "--foreground"]);
    let pid = served_by(&home, &mut foreground);
    assert_eq!(status(&home)["pid"], pid);
    stop_real(&home, pid);
}

/// The row "socket refuses or is missing, lock held": a server that has not bound its socket yet, or one that is
/// stopping.
#[test]
fn row_a_held_lock_without_a_socket_is_starting_and_each_command_waits_for_ready_or_for_the_lock_to_be_freed()
 {
    let home = Home::new();

    let held = hold_the_home(&home);
    let starting = status(&home);
    assert_eq!(
        (&starting["running"], &starting["starting"]),
        (&json!(false), &json!(true)),
        "{starting}"
    );

    // find, then ready: `server pair` uses the server that answers, and starts nothing.
    let mut watch = Watch::of(&home);
    let pair = spawn(&home, &["server", "pair"]);
    watch.await_steps(&[Step::Opened("server.lock")]);
    let fake = Fake::start(
        fake_socket(&home),
        http("200 OK", &this_build_with_a_web_app(&home).to_string()),
        None,
    );
    let answered = pair.finish().ok();
    assert_eq!(
        answered,
        json!({ "url": "http://127.0.0.1:9/", "link": "http://127.0.0.1:9/#pair=code", "opened": false })
    );
    // The identity that the wait found, the identity again for its web app, and the pairing.
    assert_eq!(
        fake.requests(),
        [
            "GET /server HTTP/1.1",
            "GET /server HTTP/1.1",
            "POST /server/pair HTTP/1.1"
        ]
    );
    nothing_started(&home);
    std::fs::remove_file(home.path().join("server.sock")).expect("the fake socket goes");

    // find, then freed: no server, and the command starts none.
    watch.clear();
    let command = spawn(&home, &["project", "list"]);
    watch.await_steps(&[Step::Opened("server.lock")]);
    free(held);
    let refused = command.finish();
    assert_eq!(refused.code, UNAVAILABLE, "{refused:?}");
    assert_eq!(message(&refused), NO_SERVER, "{refused:?}");
    nothing_started(&home);

    // server start, then ready: it finds the server that answers, and starts none.
    let held = hold_the_home(&home);
    watch.clear();
    let start = spawn(&home, &["server", "start"]);
    watch.await_steps(&[Step::Opened("server.lock")]);
    let fake = Fake::start(
        fake_socket(&home),
        http("200 OK", &this_build(&home).to_string()),
        None,
    );
    let found = start.finish().ok();
    assert_eq!(
        (&found["started"], &found["pid"]),
        (&json!(false), &json!(FAKE_PID)),
        "{found}"
    );
    assert!(
        fake.requests()
            .iter()
            .all(|request| request.starts_with("GET /server ")),
        "{:?}",
        fake.requests()
    );
    nothing_started(&home);
    std::fs::remove_file(home.path().join("server.sock")).expect("the fake socket goes");

    // server start, then freed: back to the first row, under the start lock.
    watch.clear();
    let start = spawn(&home, &["server", "start"]);
    watch.await_steps(&[Step::Opened("server.lock")]);
    free(held);
    let started = start.finish().ok();
    assert_eq!(started["started"], true, "{started}");
    let pid = started["pid"].as_u64().expect("a pid") as u32;
    assert_eq!(status(&home)["pid"], pid);
    stop_real(&home, pid);

    // stop, then freed: nothing to stop.
    let held = hold_the_home(&home);
    watch.clear();
    let stop = spawn(&home, &["server", "stop"]);
    watch.await_steps(&[Step::Opened("start.lock"), Step::Opened("server.lock")]);
    drop(held);
    assert_eq!(stop.finish().ok()["stopped"], false);

    // stop, then ready: it stops the generation that answers.
    let held = hold_the_home(&home);
    watch.clear();
    let stop = spawn(&home, &["server", "stop"]);
    watch.await_steps(&[Step::Opened("start.lock"), Step::Opened("server.lock")]);
    let fake = Fake::start(
        fake_socket(&home),
        http("200 OK", &this_build(&home).to_string()),
        Some(held),
    );
    let stopped = stop.finish().ok();
    assert_eq!(
        (&stopped["stopped"], &stopped["generation"], &stopped["pid"]),
        (&json!(true), &json!(GENERATION), &json!(FAKE_PID)),
        "{stopped}"
    );
    assert_eq!(
        fake.requests(),
        ["GET /server HTTP/1.1", "POST /server/stop HTTP/1.1"]
    );
    std::fs::remove_file(home.path().join("server.sock")).expect("the fake socket goes");

    // server start --foreground, then freed: it reserves the start, waits for the home, then serves.
    let held = hold_the_home(&home);
    watch.clear();
    let mut foreground = spawn(&home, &["server", "start", "--foreground"]);
    watch.await_steps(&[Step::Opened("start.lock"), Step::Opened("server.lock")]);
    free(held);
    let pid = served_by(&home, &mut foreground);
    assert_eq!(status(&home)["pid"], pid);
    stop_real(&home, pid);
}

/// The socket accepts and never answers. Each command waits the probe limit, five seconds, once.
#[test]
fn row_a_stalled_socket_is_never_replaced_and_its_message_says_how_to_recover() {
    let home = Home::new();
    let _never_answers = fake_socket(&home);
    let _held = hold_the_home(&home);

    assert_eq!(status(&home)["stalled"], true);
    let ensured = run(&home, &["project", "list"]);
    let stopped = run(&home, &["server", "stop"]);
    let started = run(&home, &["server", "start"]);
    let foreground = run(&home, &["server", "start", "--foreground"]);

    for (refused, outcome) in [
        (&ensured, "Nothing was started."),
        (&stopped, "Nothing was stopped."),
        (&started, "Nothing was started."),
        (&foreground, "Nothing was started."),
    ] {
        assert_eq!(refused.code, UNAVAILABLE, "{refused:?}");
        let message = message(refused);
        assert!(
            message.contains("gave no full answer")
                && message.contains(outcome)
                && message.contains("Ctrl-C"),
            "{message}"
        );
    }
    assert!(!home.path().join("server.log").exists());
    assert!(home.servers().is_empty());
}

#[test]
fn row_a_malformed_identity_is_never_replaced_nor_stopped() {
    let home = Home::new();
    let _held = hold_the_home(&home);
    let fake = Fake::start(fake_socket(&home), http("200 OK", "not json"), None);

    assert_eq!(status(&home)["malformed"], true);
    let ensured = run(&home, &["project", "list"]);
    let stopped = run(&home, &["server", "stop"]);
    let started = run(&home, &["server", "start"]);
    let foreground = run(&home, &["server", "start", "--foreground"]);

    for refused in [&ensured, &stopped, &started, &foreground] {
        assert_eq!(refused.code, UNAVAILABLE, "{refused:?}");
        assert!(
            message(refused).contains("is not a Quadratique server"),
            "{refused:?}"
        );
    }
    assert!(message(&stopped).ends_with("`quadratique server status`."));
    assert!(
        fake.requests()
            .iter()
            .all(|request| request.starts_with("GET /server ")),
        "{:?}",
        fake.requests()
    );
    assert!(!home.path().join("server.log").exists());
    assert!(home.servers().is_empty());
}

#[test]
fn row_a_server_of_another_database_is_never_replaced_nor_stopped() {
    let home = Home::new();
    let _held = hold_the_home(&home);
    let mut elsewhere = this_build(&home);
    elsewhere["database"] = json!("/elsewhere/workspace.sqlite");
    let fake = Fake::start(
        fake_socket(&home),
        http("200 OK", &elsewhere.to_string()),
        None,
    );

    assert_eq!(
        status(&home)["otherDatabase"],
        "/elsewhere/workspace.sqlite"
    );
    let ensured = run(&home, &["project", "list"]);
    let stopped = run(&home, &["server", "stop"]);
    let started = run(&home, &["server", "start"]);
    let foreground = run(&home, &["server", "start", "--foreground"]);

    for refused in [&ensured, &stopped, &started, &foreground] {
        assert_eq!(refused.code, UNAVAILABLE, "{refused:?}");
        assert!(
            message(refused).contains("serves another database, /elsewhere/workspace.sqlite"),
            "{refused:?}"
        );
    }
    assert!(
        fake.requests()
            .iter()
            .all(|request| request.starts_with("GET /server ")),
        "{:?}",
        fake.requests()
    );
    assert!(!home.path().join("server.log").exists());
}

/// Same control version, another interface: commands and `server start` refuse it and name `server stop`, which stops
/// its generation; `server start --foreground` finds a server that runs. Then `server start` starts this build's.
#[test]
fn row_a_server_of_another_build_is_refused_by_commands_and_stopped_by_its_generation() {
    let home = Home::new();
    let held = hold_the_home(&home);
    let fake = Fake::start(
        fake_socket(&home),
        http("200 OK", &another_build(&home).to_string()),
        Some(held),
    );

    assert_eq!(status(&home)["sameInterface"], false);
    let ensured = run(&home, &["project", "list"]);
    let started = run(&home, &["server", "start"]);
    for refused in [&ensured, &started] {
        assert_eq!(refused.code, UNAVAILABLE, "{refused:?}");
        assert!(
            message(refused).contains("Run `quadratique server stop`"),
            "{refused:?}"
        );
    }
    nothing_started(&home);
    let foreground = run(&home, &["server", "start", "--foreground"]);
    assert_eq!(tag(&foreground), "AlreadyRunning");
    assert_eq!(typed_failure(&foreground)["pid"], FAKE_PID);
    assert!(
        fake.requests()
            .iter()
            .all(|request| request.starts_with("GET /server ")),
        "{:?}",
        fake.requests()
    );

    let stopped = run(&home, &["server", "stop"]).ok();
    assert_eq!(
        (&stopped["stopped"], &stopped["generation"]),
        (&json!(true), &json!(GENERATION)),
        "{stopped}"
    );
    assert_eq!(
        fake.requests().last().map(String::as_str),
        Some("POST /server/stop HTTP/1.1")
    );
    std::fs::remove_file(home.path().join("server.sock")).expect("the fake socket goes");

    let started = run(&home, &["server", "start"]).ok();
    let pid = started["pid"].as_u64().expect("a pid") as u32;
    let serving = status(&home);
    assert_eq!(
        (&serving["pid"], &serving["sameInterface"]),
        (&json!(pid), &json!(true)),
        "{serving}"
    );
    stop_real(&home, pid);
}

/// A server with this build's interface that does not answer this build's control version (control version 1 only,
/// as releases 0.2 and 0.3 serve) is another build: commands refuse it and name `server stop`, which stops it.
#[test]
fn row_a_server_without_this_control_version_is_another_build_and_stopped_by_its_generation() {
    let home = Home::new();
    let held = hold_the_home(&home);
    let earlier = identity(&home, &quadratique_server::app::interface(), 1, &[1]);
    let fake = Fake::start(
        fake_socket(&home),
        http("200 OK", &earlier.to_string()),
        Some(held),
    );

    assert_eq!(status(&home)["sameInterface"], false);
    let ensured = run(&home, &["project", "list"]);
    assert_eq!(ensured.code, UNAVAILABLE, "{ensured:?}");
    assert!(
        message(&ensured).contains("is of another build")
            && message(&ensured).contains("Run `quadratique server stop`"),
        "{ensured:?}"
    );
    nothing_started(&home);

    let stopped = run(&home, &["server", "stop"]).ok();
    assert_eq!(
        (&stopped["stopped"], &stopped["generation"]),
        (&json!(true), &json!(GENERATION)),
        "{stopped}"
    );
    assert_eq!(
        fake.requests().last().map(String::as_str),
        Some("POST /server/stop HTTP/1.1")
    );
}

/// A control version this build does not know: commands and `server start` say to upgrade; a stop happens only when the
/// server still lists this build's version; `server start --foreground` finds a server that runs.
#[test]
fn row_a_newer_server_is_stopped_only_when_it_lists_this_control_version_and_never_replaced() {
    let home = Home::new();
    let held = hold_the_home(&home);
    let interface = quadratique_server::app::interface();
    let unlisted = Fake::start(
        fake_socket(&home),
        http("200 OK", &identity(&home, &interface, 3, &[3]).to_string()),
        None,
    );

    assert_eq!(status(&home)["newer"], true);
    let ensured = run(&home, &["project", "list"]);
    let refused_stop = run(&home, &["server", "stop"]);
    let refused_start = run(&home, &["server", "start"]);
    for refused in [&ensured, &refused_stop, &refused_start] {
        assert_eq!(refused.code, UNAVAILABLE, "{refused:?}");
        assert!(
            message(refused).contains("Upgrade this command line"),
            "{refused:?}"
        );
    }
    assert!(
        unlisted
            .requests()
            .iter()
            .all(|request| request.starts_with("GET /server ")),
        "{:?}",
        unlisted.requests()
    );
    nothing_started(&home);
    std::fs::remove_file(home.path().join("server.sock")).expect("the fake socket goes");

    let listed = Fake::start(
        fake_socket(&home),
        http(
            "200 OK",
            &identity(&home, &interface, 3, &[2, 3]).to_string(),
        ),
        Some(held),
    );
    let foreground = run(&home, &["server", "start", "--foreground"]);
    assert_eq!(tag(&foreground), "AlreadyRunning");
    assert!(home.servers().is_empty());
    let stopped = run(&home, &["server", "stop"]).ok();
    assert_eq!(
        (&stopped["stopped"], &stopped["generation"]),
        (&json!(true), &json!(GENERATION)),
        "{stopped}"
    );
    assert_eq!(
        listed.requests().last().map(String::as_str),
        Some("POST /server/stop HTTP/1.1")
    );
    assert!(home.servers().is_empty());
}

/// The server of this build: commands use it, `server start` finds it, `server start --foreground` refuses to serve
/// beside it, and `server stop` stops its generation.
#[test]
fn row_a_server_of_this_build_is_used_found_by_server_start_and_stopped_by_its_generation() {
    let home = Home::new();
    run(&home, &["server", "start"]).ok();
    let serving = status(&home);
    let pid = serving["pid"].as_u64().expect("a pid") as u32;
    run(&home, &["project", "list"]).ok();

    let found = run(&home, &["server", "start"]).ok();
    assert_eq!(
        (&found["started"], &found["pid"]),
        (&json!(false), &json!(pid)),
        "{found}"
    );
    let foreground = run(&home, &["server", "start", "--foreground"]);
    assert_eq!(tag(&foreground), "AlreadyRunning");
    assert_eq!(typed_failure(&foreground)["pid"], pid);
    let after = status(&home);
    assert_eq!(
        (&after["pid"], &after["generation"]),
        (&json!(pid), &serving["generation"]),
        "{after}"
    );
    assert_eq!(home.servers(), vec![pid]);

    stop_real(&home, pid);
    let log = std::fs::read_to_string(home.path().join("server.log")).expect("the server's log");
    assert!(
        !log.contains("could not stop listening"),
        "the stopped server could not close a listener: {log}"
    );
    assert!(home.servers().is_empty());
}

/// A stop, held at a step the test controls: the old server has accepted the stop and still holds the home. The stop
/// keeps `start.lock` through it, so a `server start` started then waits, and once the home is free, starts the new
/// server.
#[test]
fn a_server_start_behind_a_stop_waits_for_the_home_to_be_free_then_starts_once() {
    let home = Home::new();
    let held = hold_the_home(&home);
    let (release, released) = mpsc::channel();
    let old = Fake::start_with(
        fake_socket(&home),
        http("200 OK", &this_build(&home).to_string()),
        Some(held),
        OnStop::HoldUntil(released),
    );
    let stop = spawn(&home, &["server", "stop"]);
    old.await_stop_request();
    assert!(
        !start_lock_is_free(&home),
        "a command could start a server while the stop waits for the home"
    );
    crate::support::await_until("the old server stops listening", || {
        UnixStream::connect(home.path().join("server.sock")).is_err()
    });

    let start = spawn(&home, &["server", "start"]);
    release.send(()).expect("the old server lets go");

    let stopped = stop.finish().ok();
    assert_eq!(
        (&stopped["stopped"], &stopped["pid"]),
        (&json!(true), &json!(FAKE_PID)),
        "{stopped}"
    );
    let started = start.finish().ok();
    assert_eq!(started["started"], true, "{started}");
    let pid = started["pid"].as_u64().expect("a pid") as u32;
    assert_eq!(home.servers(), vec![pid]);
    stop_real(&home, pid);
}

/// A stop that saw generation A, then waited for `start.lock` while a handoff published B, stops nothing: it says
/// which generation it meant and which serves.
#[test]
fn a_stop_that_waited_for_the_start_lock_refuses_a_generation_it_did_not_see() {
    const SUCCESSOR: &str = "fedcba9876543210fedcba9876543210";
    let home = Home::new();
    let held = hold_the_home(&home);
    let handoff = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(home.path().join("start.lock"))
        .expect("the start lock");
    handoff.lock().expect("a handoff holds the start lock");
    let first = Fake::start(
        fake_socket(&home),
        http("200 OK", &this_build(&home).to_string()),
        None,
    );
    let mut watch = Watch::of(&home);
    let stop = spawn(&home, &["server", "stop"]);
    watch.await_steps(&[Step::Opened("start.lock")]);
    std::fs::remove_file(home.path().join("server.sock")).expect("the first socket goes");
    let mut successor = this_build(&home);
    successor["generation"] = json!(SUCCESSOR);
    let second = Fake::start(
        fake_socket(&home),
        http("200 OK", &successor.to_string()),
        Some(held),
    );
    drop(handoff);

    let refused = stop.finish();

    assert_eq!(refused.code, UNAVAILABLE, "{refused:?}");
    let message = message(&refused);
    assert!(
        message.contains(GENERATION)
            && message.contains(SUCCESSOR)
            && message.contains("Nothing was stopped."),
        "{message}"
    );
    assert_eq!(first.requests(), ["GET /server HTTP/1.1"]);
    assert!(
        second
            .requests()
            .iter()
            .all(|request| request.starts_with("GET /server ")),
        "{:?}",
        second.requests()
    );
}

/// A newer server is checked for its database and its generation before its control versions: another database is
/// refused even when it lists this control version, and an identity without a generation is malformed.
#[test]
fn a_newer_server_of_another_database_or_without_a_generation_is_never_stopped() {
    let home = Home::new();
    let _held = hold_the_home(&home);
    let interface = quadratique_server::app::interface();
    let mut elsewhere = identity(&home, &interface, 3, &[2, 3]);
    elsewhere["database"] = json!("/elsewhere/workspace.sqlite");
    let other_database = Fake::start(
        fake_socket(&home),
        http("200 OK", &elsewhere.to_string()),
        None,
    );

    assert_eq!(
        status(&home)["otherDatabase"],
        "/elsewhere/workspace.sqlite"
    );
    let refused = run(&home, &["server", "stop"]);
    assert_eq!(refused.code, UNAVAILABLE, "{refused:?}");
    assert!(
        message(&refused).contains("serves another database"),
        "{refused:?}"
    );
    assert!(
        other_database
            .requests()
            .iter()
            .all(|request| request.starts_with("GET /server ")),
        "{:?}",
        other_database.requests()
    );
    std::fs::remove_file(home.path().join("server.sock")).expect("the fake socket goes");

    let mut nameless = identity(&home, &interface, 3, &[2, 3]);
    nameless
        .as_object_mut()
        .expect("an object")
        .remove("generation");
    let without_generation = Fake::start(
        fake_socket(&home),
        http("200 OK", &nameless.to_string()),
        None,
    );

    assert_eq!(status(&home)["malformed"], true);
    let refused = run(&home, &["server", "stop"]);
    assert_eq!(refused.code, UNAVAILABLE, "{refused:?}");
    assert!(message(&refused).contains("generation"), "{refused:?}");
    assert!(
        without_generation
            .requests()
            .iter()
            .all(|request| request.starts_with("GET /server ")),
        "{:?}",
        without_generation.requests()
    );
}

/// The server read the whole stop request and closed without an answer, then let go of the home: the stop is not
/// confirmed, which is neither "nothing was running" nor "could not connect".
#[test]
fn a_stop_whose_answer_is_lost_says_it_is_not_confirmed_and_what_the_lock_shows() {
    let home = Home::new();
    let held = hold_the_home(&home);
    let lost = Fake::start_with(
        fake_socket(&home),
        http("200 OK", &this_build(&home).to_string()),
        Some(held),
        OnStop::LoseAnswer,
    );

    let stopped = run(&home, &["server", "stop"]);

    assert_eq!(stopped.code, UNAVAILABLE, "{stopped:?}");
    let message = message(&stopped);
    assert!(
        message.contains(&format!(
            "the stop of generation {GENERATION} is not confirmed"
        )) && message.contains("the answer was lost")
            && message.contains("lock is free"),
        "{message}"
    );
    assert_eq!(
        lost.requests().last().map(String::as_str),
        Some("POST /server/stop HTTP/1.1")
    );
}

/// A server that answers the stop request with another status than `202` or `409` is named with how to end it by hand,
/// with the pid it gave, and nothing is stopped. Only a `405` gets the note about a build between the socket and the
/// stop request (pull requests 34 and 36 of main, never released).
#[test]
fn a_server_that_does_not_serve_the_stop_request_is_named_with_how_to_end_it() {
    for (status, historical) in [
        ("405 Method Not Allowed", true),
        ("503 Service Unavailable", false),
    ] {
        let home = Home::new();
        let held = hold_the_home(&home);
        let serving = Fake::start_with(
            fake_socket(&home),
            http("200 OK", &this_build(&home).to_string()),
            Some(held),
            OnStop::Answer(status),
        );

        let stopped = run(&home, &["server", "stop"]);

        assert_eq!(stopped.code, UNAVAILABLE, "{status}: {stopped:?}");
        let message = message(&stopped);
        let code = &status[..3];
        for expected in [
            &format!("the stop request got status {code}"),
            "Nothing was stopped.",
            "End it yourself, then run the command again",
            "Ctrl-C",
            &format!("ps -p {FAKE_PID} -o args"),
        ] {
            assert!(message.contains(expected), "{expected}: {message}");
        }
        assert_eq!(
            message.contains("between the socket and the stop request"),
            historical,
            "{message}"
        );
        assert_eq!(
            serving.requests().last().map(String::as_str),
            Some("POST /server/stop HTTP/1.1")
        );
    }
}

/// A lock that cannot be looked at is the row "reachable: false" with a reason that names it: status answers, and no
/// command, `server start` included, starts or stops anything.
#[test]
fn a_lock_path_that_cannot_be_used_is_unreachable_and_named() {
    let home = Home::new();
    let lock = home.path().join("server.lock");
    std::fs::create_dir(&lock).expect("a folder where the lock should be");

    let status = status(&home);
    let ensured = run(&home, &["project", "list"]);
    let started = run(&home, &["server", "start"]);
    let stopped = run(&home, &["server", "stop"]);

    assert_eq!(status["reachable"], false, "{status}");
    let reason = status["reason"].as_str().expect("a reason");
    let lock = lock.canonicalize().expect("the lock's path");
    assert!(reason.contains(&lock.display().to_string()), "{reason}");
    for refused in [&ensured, &started] {
        assert_eq!(refused.code, UNAVAILABLE, "{refused:?}");
        assert!(
            message(refused).contains("Nothing was started"),
            "{refused:?}"
        );
    }
    assert_eq!(stopped.code, UNAVAILABLE, "{stopped:?}");
    assert!(
        message(&stopped).contains("Nothing was stopped"),
        "{stopped:?}"
    );
    assert!(home.servers().is_empty());
}
