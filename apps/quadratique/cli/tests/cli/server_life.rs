use serde_json::{Value, json};

use crate::support::{
    HeldPort, Home, Process, Repository, await_exit, call_failure, kill, outside, typed_failure,
};

const NO_SERVER: &str =
    "No Quadratique server runs. Run `quadratique server start`, then run this command again.";

/// Nothing runs and nothing was started: no server process, no socket, no log.
fn nothing_runs(home: &Home) {
    assert!(home.servers().is_empty(), "a server runs");
    assert!(!home.path().join("server.sock").exists(), "a socket exists");
    assert!(
        !home.path().join("server.log").exists(),
        "a server was spawned"
    );
}

#[test]
fn with_no_server_a_command_fails_naming_server_start_and_starts_nothing() {
    let home = Home::new();
    let elsewhere = outside();

    for args in [
        &["ready"][..],
        &["project", "list"],
        &["create", "--title", "Parse", "--acceptance", "It parses."],
        &["server", "sign-out"],
        &["server", "pair"],
    ] {
        let refused = home.quadratique(elsewhere.path()).args(args).run();
        assert_eq!(refused.code, 4, "{args:?}: {refused:?}");
        assert_eq!(
            call_failure(&refused),
            json!({ "kind": "unavailable", "message": NO_SERVER }),
            "{args:?}"
        );
    }
    nothing_runs(&home);
}

#[test]
fn with_no_server_list_shows_the_forwarded_capabilities_unavailable_and_starts_nothing() {
    let home = Home::new();
    let elsewhere = outside();

    let listed = home.quadratique(elsewhere.path()).args(["list"]).run().ok();

    let capability = |id: &str| {
        listed
            .as_array()
            .expect("a list")
            .iter()
            .find(|entry| entry["id"] == id)
            .unwrap_or_else(|| panic!("{id} is not listed: {listed}"))
            .clone()
    };
    for local in [
        "server.start",
        "server.status",
        "server.stop",
        "workspace.init",
    ] {
        assert_eq!(capability(local)["available"], true, "{local}");
    }
    for forwarded in ["issue.ready", "project.list", "issue.create"] {
        let entry = capability(forwarded);
        assert_eq!(
            (&entry["available"], &entry["reason"]),
            (&json!(false), &json!(NO_SERVER)),
            "{entry}"
        );
    }
    nothing_runs(&home);
}

#[test]
fn server_start_starts_one_server_that_later_commands_use_and_stop_ends_it() {
    let home = Home::new();
    let elsewhere = outside();

    let started = home.start_server(&[]);
    let pid = home.served_pid().expect("the server answers on its socket");
    assert_eq!(
        started,
        json!({ "started": true, "pid": pid, "log": home.path().canonicalize().expect("a real path").join("server.log") })
    );
    assert_eq!(home.servers(), vec![pid]);

    let projects = home
        .quadratique(elsewhere.path())
        .args(["project", "list"])
        .run()
        .ok();
    assert_eq!(projects, json!({ "items": [] }));
    home.quadratique(elsewhere.path())
        .args(["instructions"])
        .run()
        .ok();
    assert_eq!(home.served_pid(), Some(pid));
    assert_eq!(home.servers(), vec![pid]);

    let stopped = home
        .quadratique(elsewhere.path())
        .args(["server", "stop"])
        .run()
        .ok();
    assert_eq!(stopped["stopped"], true);
    assert_eq!(stopped["pid"], pid);
    assert!(home.served().is_none());
    await_exit(pid);
    assert!(home.servers().is_empty());

    let refused = home
        .quadratique(elsewhere.path())
        .args(["project", "list"])
        .run();
    assert_eq!(refused.code, 4, "{refused:?}");
    assert!(home.servers().is_empty());
}

#[test]
fn a_server_that_died_is_not_replaced_by_a_command_and_server_start_opens_the_same_data() {
    let home = Home::started();
    let elsewhere = outside();
    let run = |args: &[&str]| home.quadratique(elsewhere.path()).args(args).run();
    run(&["project", "create", "--key", "KEEP", "--name", "Kept"]).ok();
    run(&[
        "create",
        "--project",
        "KEEP",
        "--title",
        "Survives",
        "--acceptance",
        "It is done.",
    ])
    .ok();
    let dead = home.served_pid().expect("the server answers");

    kill(dead);
    await_exit(dead);
    assert!(
        home.path().join("server.sock").exists(),
        "the stale socket stays"
    );

    let refused = run(&["show", "--issue", "KEEP-1", "--json"]);
    assert_eq!(refused.code, 4, "{refused:?}");
    assert_eq!(call_failure(&refused)["message"], NO_SERVER);
    assert!(home.servers().is_empty(), "a command replaced the server");
    assert!(home.served().is_none());

    let started = home.start_server(&[]);
    assert_eq!(started["started"], true, "{started}");
    let replaced = home.served_pid().expect("a new server answers");
    assert_ne!(replaced, dead);
    assert_eq!(home.servers(), vec![replaced]);
    let shown = run(&["show", "--issue", "KEEP-1", "--json"]).ok();
    assert_eq!(shown["issue"]["title"], "Survives");
    let history = run(&["history", "query", "--issue", "KEEP-1"]).ok();
    let operations: Vec<&Value> = history["items"]
        .as_array()
        .expect("the changes")
        .iter()
        .map(|change| &change["operation"])
        .collect();
    assert_eq!(operations, [&json!("issue.create")]);
}

#[test]
fn server_starts_that_run_together_in_a_fresh_home_share_one_server_and_one_says_it_started_it() {
    const STARTERS: usize = 8;
    let home = Home::new();
    let elsewhere = outside();

    let children: Vec<_> = (0..STARTERS)
        .map(|_| {
            home.quadratique(elsewhere.path())
                .args(["server", "start"])
                .spawn()
        })
        .collect();
    let answers: Vec<Value> = children
        .into_iter()
        .map(|child| child.finish().ok())
        .collect();

    let pid = home.served_pid().expect("the server answers");
    assert_eq!(home.servers(), vec![pid]);
    assert!(
        answers.iter().all(|answer| answer["pid"] == pid),
        "{answers:?}"
    );
    let starters = answers
        .iter()
        .filter(|answer| answer["started"] == true)
        .count();
    assert_eq!(starters, 1, "{answers:?}");
}

#[test]
fn server_start_with_the_same_settings_or_no_flags_finds_the_server_and_starts_none() {
    let home = Home::new();
    let first = home.start_server(&["--ui", "0"]);
    let pid = first["pid"].clone();
    let port = first["ui"].as_u64().expect("the port of the web app");
    let web = format!("http://127.0.0.1:{port}/");

    let same = home.start_server(&["--ui", &port.to_string()]);
    let any_port = home.start_server(&["--ui", "0"]);
    let no_flags = home.start_server(&[]);

    for found in [&same, &any_port, &no_flags] {
        assert_eq!(
            (
                &found["started"],
                &found["pid"],
                &found["ui"],
                &found["web"]
            ),
            (&json!(false), &pid, &json!(port), &json!(web)),
            "{found}"
        );
        assert!(found.get("link").is_none(), "{found}");
        assert!(
            found["pair"]
                .as_str()
                .is_some_and(|pair| pair.contains("quadratique server pair")),
            "{found}"
        );
    }
    assert_eq!(home.servers().len(), 1);
}

#[test]
fn server_start_with_other_settings_is_refused_and_leaves_the_server_as_it_is() {
    let home = Home::new();
    let elsewhere = outside();
    let first = home.start_server(&["--ui", "0"]);
    let pid = first["pid"].as_u64().expect("a pid") as u32;
    let port = first["ui"].as_u64().expect("the port of the web app");
    let generation = home.served().expect("the server answers")["generation"].clone();

    let other_port = HeldPort::new();
    for flags in [
        vec!["--ui".to_owned(), other_port.port.to_string()],
        vec![
            "--ui".to_owned(),
            "0".to_owned(),
            "--origin".to_owned(),
            "http://quadratique.localhost".to_owned(),
        ],
    ] {
        let refused = home
            .quadratique(elsewhere.path())
            .args(["server", "start"])
            .args(&flags)
            .run();
        assert_eq!(refused.code, 1, "{flags:?}: {refused:?}");
        let failure = typed_failure(&refused);
        assert_eq!(
            (&failure["_tag"], &failure["pid"], &failure["ui"]),
            (&json!("RunsWithOtherSettings"), &json!(pid), &json!(port)),
            "{failure}"
        );
        assert!(
            failure["message"]
                .as_str()
                .is_some_and(|message| message.contains("quadratique server stop")),
            "{failure}"
        );
    }

    let foreground = home
        .quadratique(elsewhere.path())
        .args(["server", "start", "--foreground"])
        .run();
    assert_eq!(foreground.code, 1, "{foreground:?}");
    let failure = typed_failure(&foreground);
    assert_eq!(
        (&failure["_tag"], &failure["pid"]),
        (&json!("AlreadyRunning"), &json!(pid)),
        "{failure}"
    );

    let served = home.served().expect("the server still answers");
    assert_eq!(
        (&served["pid"], &served["generation"]),
        (&json!(pid), &generation),
        "{served}"
    );
    assert_eq!(home.servers(), vec![pid]);
}

#[test]
fn an_origin_without_ui_or_an_invalid_origin_is_refused_before_anything_is_written() {
    let home = Home::new();
    let elsewhere = outside();

    for (flags, reason) in [
        (
            &["--origin", "http://quadratique.localhost"][..],
            "origin needs ui",
        ),
        (
            &["--ui", "0", "--origin", "http://quadratique.localhost/app"],
            "has a path",
        ),
        (
            &["--ui", "0", "--origin", "http://quadratique.localhost?a=1"],
            "has a query",
        ),
        (
            &["--ui", "0", "--origin", "ftp://quadratique.localhost"],
            "does not start with http:// or https://",
        ),
        (
            &[
                "--ui",
                "0",
                "--origin",
                "http://quadratique.localhost:99999",
            ],
            "is not a number from 1 to 65535",
        ),
    ] {
        let refused = home
            .quadratique(elsewhere.path())
            .args(["server", "start"])
            .args(flags)
            .run();
        assert_eq!(refused.code, 3, "{flags:?}: {refused:?}");
        let failure = call_failure(&refused);
        assert_eq!(failure["kind"], "invalid-input", "{failure}");
        assert!(
            failure["message"]
                .as_str()
                .is_some_and(|message| message.contains(reason)),
            "{reason}: {failure}"
        );
    }

    let written: Vec<_> = std::fs::read_dir(home.path())
        .expect("the home")
        .flatten()
        .map(|entry| entry.file_name())
        .collect();
    assert!(written.is_empty(), "the home holds {written:?}");
    assert!(home.servers().is_empty());
}

#[test]
fn a_port_that_another_program_listens_on_is_refused_and_no_server_is_left() {
    let home = Home::new();
    let elsewhere = outside();
    let taken = std::net::TcpListener::bind("127.0.0.1:0").expect("a loopback port");
    let port = taken.local_addr().expect("its address").port();

    for flags in [&[][..], &["--foreground"]] {
        let refused = home
            .quadratique(elsewhere.path())
            .args(["server", "start", "--ui", &port.to_string()])
            .args(flags)
            .run();

        assert_eq!(refused.code, 1, "{flags:?}: {refused:?}");
        let failure = typed_failure(&refused);
        assert_eq!(
            (&failure["_tag"], &failure["port"]),
            (&json!("PortInUse"), &json!(port)),
            "{failure}"
        );
        assert!(
            failure["message"]
                .as_str()
                .is_some_and(|message| message.contains(&port.to_string())),
            "{failure}"
        );
        assert!(home.servers().is_empty(), "{flags:?}");
        assert!(home.served().is_none(), "{flags:?}");
    }
}

/// A socket that holds `port` of `[::1]` as a program listening there would, or `None` when the machine has no IPv6
/// loopback.
fn ipv6_loopback(port: u16) -> Option<std::io::Result<std::net::TcpListener>> {
    let address = std::net::SocketAddr::from((std::net::Ipv6Addr::LOCALHOST, port));
    match std::net::TcpListener::bind(address) {
        Err(error) if error.kind() == std::io::ErrorKind::AddrNotAvailable => None,
        bound => Some(bound),
    }
}

#[test]
fn the_server_holds_its_port_of_ipv6_loopback_where_localhost_may_resolve() {
    let home = Home::new();
    let elsewhere = outside();
    let Some(Ok(held)) = ipv6_loopback(0) else {
        return;
    };
    let port = held.local_addr().expect("its address").port();

    for flags in [&[][..], &["--foreground"]] {
        let refused = home
            .quadratique(elsewhere.path())
            .args(["server", "start", "--ui", &port.to_string()])
            .args(flags)
            .run();
        assert_eq!(
            typed_failure(&refused)["_tag"],
            json!("PortInUse"),
            "{flags:?}: {refused:?}"
        );
        assert!(home.servers().is_empty(), "{flags:?}");
    }
    drop(held);

    let started = home
        .quadratique(elsewhere.path())
        .args(["server", "start", "--ui", "0"])
        .run()
        .ok();
    let port = started["ui"].as_u64().expect("a port") as u16;
    let bound = ipv6_loopback(port).expect("IPv6 loopback");
    assert_eq!(
        bound.map_err(|error| error.kind()).err(),
        Some(std::io::ErrorKind::AddrInUse),
        "another program can take port {port} of [::1]"
    );
}

#[test]
fn a_home_inside_a_git_working_tree_is_refused_before_any_file_is_written_there() {
    let home = Home::new();
    let repository = Repository::new();
    let inside = repository.root.join("quadratique-home");

    let refused = home
        .quadratique(&repository.root)
        .env("QUADRATIQUE_HOME", &inside.display().to_string())
        .args(["server", "start"])
        .run();

    assert_ne!(refused.code, 0, "{refused:?}");
    assert!(refused.stderr.contains("git working tree"), "{refused:?}");
    assert!(!inside.exists(), "files were written into the repository");
}

#[test]
fn a_home_under_an_empty_git_folder_is_not_taken_for_a_git_working_tree() {
    let home = Home::new();
    std::fs::create_dir(home.path().join(".git")).expect("an empty .git folder");
    let data = home.path().join(".local/share/quadratique");
    let data = data.display().to_string();
    let in_data = |args: &[&str]| {
        home.quadratique(home.path())
            .env("QUADRATIQUE_HOME", &data)
            .args(args)
            .run()
            .ok()
    };

    assert_eq!(in_data(&["server", "start"])["started"], true);
    assert_eq!(in_data(&["project", "list"]), json!({ "items": [] }));
    assert_eq!(in_data(&["server", "stop"])["stopped"], true);
}

#[test]
fn a_relative_home_names_one_directory_for_the_command_and_its_server() {
    let home = Home::new();
    let relative = "relative-home";
    let in_relative = |args: &[&str]| {
        home.quadratique(home.path())
            .env("QUADRATIQUE_HOME", relative)
            .args(args)
            .run()
            .ok()
    };

    assert_eq!(in_relative(&["server", "start"])["started"], true);
    assert_eq!(in_relative(&["project", "list"]), json!({ "items": [] }));
    let directory = home.path().join(relative);
    assert!(directory.join("workspace.db").exists());
    assert!(!directory.join(relative).exists());
    assert_eq!(in_relative(&["server", "stop"])["stopped"], true);
}

#[test]
fn commands_with_and_without_a_runtime_directory_find_the_same_server_of_the_default_home() {
    let home = Home::new();
    let elsewhere = outside();
    let data = home.path().join("data");
    let runtime_directory = home.path().join("run");
    std::fs::create_dir(&runtime_directory).expect("a runtime directory");
    let in_default_home = || {
        home.quadratique(elsewhere.path())
            .without_env("QUADRATIQUE_HOME")
            .env("XDG_DATA_HOME", &data.display().to_string())
    };

    let before = in_default_home().args(["server", "status"]).run().ok();
    assert_eq!(before["running"], false);
    let started = in_default_home()
        .args(["server", "start", "--ui", "0"])
        .run()
        .ok();
    let pid = started["pid"].clone();

    let seen = in_default_home()
        .env("XDG_RUNTIME_DIR", &runtime_directory.display().to_string())
        .args(["server", "status"])
        .run()
        .ok();
    assert_eq!(
        (&seen["running"], &seen["pid"], &seen["web"]),
        (&json!(true), &pid, &started["web"]),
        "{seen}"
    );

    let found = in_default_home()
        .env("XDG_RUNTIME_DIR", &runtime_directory.display().to_string())
        .args(["server", "start", "--ui", "0"])
        .run()
        .ok();
    assert_eq!(
        (&found["started"], &found["pid"], &found["web"]),
        (&json!(false), &pid, &started["web"]),
        "{found}"
    );
    assert_eq!(home.servers().len(), 1);
}

/// The answer comes over the socket, and names no TCP address of the command line.
#[test]
fn server_status_reaches_the_server_over_its_socket_and_reports_its_generation_and_control_version()
{
    use std::os::unix::fs::{FileTypeExt, PermissionsExt};

    let home = Home::started();
    let elsewhere = outside();
    let pid = home.served_pid().expect("the server answers");
    let socket = home.path().join("server.sock");
    let socket_meta = std::fs::symlink_metadata(&socket).expect("the socket");
    assert!(socket_meta.file_type().is_socket());
    assert_eq!(socket_meta.permissions().mode() & 0o777, 0o600);

    let status = home
        .quadratique(elsewhere.path())
        .args(["server", "status"])
        .run()
        .ok();

    assert_eq!(status["running"], true, "{status}");
    assert_eq!(status["sameInterface"], true, "{status}");
    assert_eq!(status["pid"], pid, "{status}");
    assert_eq!(status.get("url"), None, "{status}");
    assert_eq!(status.get("runtime"), None, "{status}");
    assert_eq!(status.get("web"), None, "{status}");
    assert_eq!(status.get("ui"), None, "{status}");
    assert_eq!(status.get("origin"), None, "{status}");
    assert_eq!(status["control"], 2, "{status}");
    assert_eq!(status["started"], "background", "{status}");
    let generation = status["generation"].as_str().expect("a generation");
    assert!(
        generation.len() == 32 && generation.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "{status}"
    );

    let stopped = home
        .quadratique(elsewhere.path())
        .args(["server", "stop"])
        .run()
        .ok();
    assert_eq!(stopped["stopped"], true, "{stopped}");
}

#[test]
fn a_home_that_the_policy_refuses_gets_no_lock_file_and_no_server() {
    use std::os::unix::fs::PermissionsExt;

    let home = Home::new();
    let elsewhere = outside();
    std::fs::set_permissions(home.path(), std::fs::Permissions::from_mode(0o750))
        .expect("a home its group may read");

    for args in [&["server", "start"][..], &["project", "list"]] {
        let refused = home.quadratique(elsewhere.path()).args(args).run();

        assert_eq!(refused.code, 5, "{args:?}: {refused:?}");
        assert!(
            refused.stderr.contains("is not private") && refused.stderr.contains("chmod 700"),
            "{refused:?}"
        );
    }
    let left: Vec<_> = std::fs::read_dir(home.path())
        .expect("the home")
        .flatten()
        .map(|entry| entry.file_name())
        .collect();
    assert!(left.is_empty(), "the refused home holds {left:?}");
    assert!(home.servers().is_empty());
}

#[test]
fn a_missing_default_home_is_made_private_with_the_folders_above_it() {
    use std::os::unix::fs::PermissionsExt;

    let home = Home::new();
    let elsewhere = outside();
    let data = home.path().join("data");

    let status = home
        .quadratique(elsewhere.path())
        .without_env("QUADRATIQUE_HOME")
        .env("XDG_DATA_HOME", &data.display().to_string())
        .args(["server", "status"])
        .run()
        .ok();

    assert_eq!(status["running"], false, "{status}");
    for folder in [data.clone(), data.join("quadratique")] {
        let mode = std::fs::metadata(&folder)
            .expect("the folder")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o700, "{}", folder.display());
    }
}

/// A person stops `quadratique server start --foreground` with Ctrl-C in its terminal, and a supervisor with SIGTERM.
#[test]
fn sigterm_and_sigint_stop_a_server_started_in_the_foreground() {
    use rustix::process::{Pid, Signal, kill_process};

    for signal in [Signal::TERM, Signal::INT] {
        let home = Home::new();
        let elsewhere = outside();
        let mut server: Process = home
            .quadratique(elsewhere.path())
            .args(["server", "start", "--foreground"])
            .spawn();
        let pid = server.id();
        home.await_served_by(pid);
        let status = home
            .quadratique(elsewhere.path())
            .args(["server", "status"])
            .run()
            .ok();
        assert_eq!(
            (&status["pid"], &status["started"]),
            (&json!(pid), &json!("foreground")),
            "{status}"
        );

        kill_process(
            Pid::from_raw(i32::try_from(pid).expect("a pid")).expect("a pid"),
            signal,
        )
        .expect("the signal is sent");
        let ended = server.finish();

        assert_eq!(ended.code, 0, "{signal:?}: {ended:?}");
        assert_eq!(
            ended.json(),
            json!({ "started": true, "pid": pid, "stopped": true }),
            "{signal:?}"
        );
        assert!(
            ended
                .stderr
                .contains(&format!("quadratique server: pid {pid}, database ")),
            "{ended:?}"
        );
        assert!(!home.path().join("server.sock").exists(), "{signal:?}");
        let status = home
            .quadratique(elsewhere.path())
            .args(["server", "status"])
            .run()
            .ok();
        assert_eq!(status["running"], false, "{signal:?}: {status}");
    }
}
