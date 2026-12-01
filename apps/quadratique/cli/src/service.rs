//! `quadratique service install` keeps the server up across reboots: a systemd user unit on Linux, a LaunchAgent on
//! macOS, that runs this binary's `serve --take-over`. The server reads its port and origin from the data folder, so the
//! unit names no flag that could go out of date. `quadratique service uninstall` removes it. Both may run again: an
//! install replaces the unit, an earlier install's included, and restarts the server it runs.
//! docs/decisions/0005-a-port-and-an-origin-saved-and-a-service.md.

// Elsewhere both commands refuse, and the unit and the agent are only rendered by the tests.
#![cfg_attr(not(any(target_os = "linux", target_os = "macos")), allow(dead_code))]

use std::path::{Path, PathBuf};

use acid_cat_core::Kind;
use acid_cat_core::cli::{CliIo, exit};
use serde_json::{Value, json};

use crate::commands::{print_json, report};

pub const USAGE: &str = "service install: keep the server running across reboots, as a systemd user unit (Linux) or a LaunchAgent (macOS) that runs this binary's serve --take-over with the port and origin saved in the data folder; it replaces a unit an earlier install wrote, and starts or restarts the server now. On Linux it starts at login, or at boot once loginctl enable-linger is on; the answer says which. service uninstall: stop it and remove the unit.";

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const UNIT: &str = "quadratique.service";
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const AGENT: &str = "quadratique.serve";
/// What the server's environment keeps from the installer's: where the data folder is.
const CARRIED: [&str; 2] = ["QUADRATIQUE_HOME", "XDG_DATA_HOME"];

pub async fn service(words: &[&str], io: &mut CliIo) -> i32 {
    let answer = match words {
        ["install"] => install().await,
        ["uninstall"] => uninstall().await,
        _ => {
            return report(
                io,
                Kind::InvalidInput,
                "Give one of: quadratique service install, quadratique service uninstall.",
            );
        }
    };
    match answer {
        Ok(value) => {
            print_json(io, &value);
            exit::VALUE
        }
        Err(message) => report(io, Kind::Unavailable, message),
    }
}

/// The variables of [`CARRIED`] that the installer's environment sets, with their values.
fn carried() -> Vec<(&'static str, String)> {
    CARRIED
        .iter()
        .filter_map(|name| {
            std::env::var(name)
                .ok()
                .filter(|value| !value.is_empty())
                .map(|value| (*name, value))
        })
        .collect()
}

fn this_binary() -> Result<PathBuf, String> {
    std::env::current_exe().map_err(|error| format!("the path of this binary is unknown: {error}"))
}

fn home_folder() -> Result<PathBuf, String> {
    std::env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| "HOME is not set, so the unit has no folder to go in".to_owned())
}

/// Runs `program` with `args`, and gives its error output when it fails.
async fn run(program: &str, args: &[&str]) -> Result<String, String> {
    let output = tokio::process::Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .await
        .map_err(|error| format!("`{program}` did not run: {error}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if output.status.success() {
        return Ok(stdout);
    }
    let said = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    Err(format!(
        "`{program} {}` failed ({}): {said}",
        args.join(" "),
        output.status
    ))
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)
            .map_err(|error| format!("{} cannot be made: {error}", folder.display()))?;
    }
    std::fs::write(path, text)
        .map_err(|error| format!("{} cannot be written: {error}", path.display()))
}

fn remove(path: &Path) -> Result<bool, String> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("{} cannot be removed: {error}", path.display())),
    }
}

#[cfg(target_os = "linux")]
fn unit_path() -> Result<PathBuf, String> {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|folder| folder.is_absolute())
        .map_or_else(|| home_folder().map(|home| home.join(".config")), Ok)?;
    Ok(config.join("systemd/user").join(UNIT))
}

#[cfg(target_os = "linux")]
async fn install() -> Result<Value, String> {
    let path = unit_path()?;
    let binary = this_binary()?;
    write(&path, &unit(&binary, &carried()))?;
    run("systemctl", &["--user", "daemon-reload"]).await?;
    run("systemctl", &["--user", "enable", UNIT]).await?;
    // A restart starts a stopped unit too, and moves a running one to this binary and this unit.
    run("systemctl", &["--user", "restart", UNIT]).await?;
    let uid = quadratique_server::home::own_account().to_string();
    let linger = run(
        "loginctl",
        &["show-user", &uid, "--property=Linger", "--value"],
    )
    .await
    .unwrap_or_default();
    let mut answer = json!({
        "installed": path,
        "runs": format!("{} serve --take-over", binary.display()),
    });
    if linger == "yes" {
        answer["starts"] = json!("at boot");
    } else {
        answer["starts"] = json!("at login");
        answer["atBoot"] =
            json!("run `loginctl enable-linger` so that it starts at boot, before you log in");
    }
    Ok(answer)
}

#[cfg(target_os = "linux")]
async fn uninstall() -> Result<Value, String> {
    let path = unit_path()?;
    if !path.exists() {
        return Ok(json!({ "removed": false, "unit": path }));
    }
    run("systemctl", &["--user", "disable", "--now", UNIT]).await?;
    remove(&path)?;
    run("systemctl", &["--user", "daemon-reload"]).await?;
    Ok(json!({ "removed": true, "unit": path }))
}

/// The unit: this binary's `serve --take-over`, started again after a crash but not after a refusal of its data folder
/// (status 5), which starting again cannot fix.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn unit(binary: &Path, environment: &[(&str, String)]) -> String {
    let mut text = String::from("[Unit]\nDescription=Quadratique server\n\n[Service]\n");
    text.push_str(&format!(
        "ExecStart=\"{}\" serve --take-over\n",
        systemd_quoted(&binary.display().to_string())
    ));
    for (name, value) in environment {
        text.push_str(&format!(
            "Environment=\"{}\"\n",
            systemd_quoted(&format!("{name}={value}"))
        ));
    }
    text.push_str(
        "Restart=on-failure\nRestartPreventExitStatus=5\n\n[Install]\nWantedBy=default.target\n",
    );
    text
}

/// Inside double quotes in a unit file: `\` and `"` are escaped, `%` starts a specifier and `$` a variable.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn systemd_quoted(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%")
        .replace('$', "$$")
}

#[cfg(target_os = "macos")]
fn agent_path() -> Result<PathBuf, String> {
    Ok(home_folder()?
        .join("Library/LaunchAgents")
        .join(format!("{AGENT}.plist")))
}

#[cfg(target_os = "macos")]
async fn install() -> Result<Value, String> {
    let path = agent_path()?;
    let binary = this_binary()?;
    let domain = format!("gui/{}", quadratique_server::home::own_account());
    // An agent that is not loaded refuses `bootout`: that is the state wanted.
    let _ = run("launchctl", &["bootout", &format!("{domain}/{AGENT}")]).await;
    write(&path, &agent(&binary, &carried()))?;
    run(
        "launchctl",
        &["bootstrap", &domain, &path.display().to_string()],
    )
    .await?;
    Ok(json!({
        "installed": path,
        "runs": format!("{} serve --take-over", binary.display()),
        "starts": "at login",
    }))
}

#[cfg(target_os = "macos")]
async fn uninstall() -> Result<Value, String> {
    let path = agent_path()?;
    if !path.exists() {
        return Ok(json!({ "removed": false, "agent": path }));
    }
    let domain = format!("gui/{}", quadratique_server::home::own_account());
    let _ = run("launchctl", &["bootout", &format!("{domain}/{AGENT}")]).await;
    remove(&path)?;
    Ok(json!({ "removed": true, "agent": path }))
}

/// The LaunchAgent: started at login, and again after a failure only.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn agent(binary: &Path, environment: &[(&str, String)]) -> String {
    let string = |text: &str| format!("<string>{}</string>", xml_escaped(text));
    let mut text = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n",
    );
    text.push_str(&format!("  <key>Label</key>\n  {}\n", string(AGENT)));
    text.push_str(&format!(
        "  <key>ProgramArguments</key>\n  <array>\n    {}\n    {}\n    {}\n  </array>\n",
        string(&binary.display().to_string()),
        string("serve"),
        string("--take-over")
    ));
    if !environment.is_empty() {
        text.push_str("  <key>EnvironmentVariables</key>\n  <dict>\n");
        for (name, value) in environment {
            text.push_str(&format!(
                "    <key>{}</key>\n    {}\n",
                xml_escaped(name),
                string(value)
            ));
        }
        text.push_str("  </dict>\n");
    }
    text.push_str("  <key>RunAtLoad</key>\n  <true/>\n  <key>KeepAlive</key>\n  <dict>\n    <key>SuccessfulExit</key>\n    <false/>\n  </dict>\n</dict>\n</plist>\n");
    text
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn xml_escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
async fn install() -> Result<Value, String> {
    Err("service install works with systemd on Linux and launchd on macOS".to_owned())
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
async fn uninstall() -> Result<Value, String> {
    Err("service uninstall works with systemd on Linux and launchd on macOS".to_owned())
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{agent, unit};

    #[test]
    fn the_unit_runs_this_binary_with_the_data_folder_of_the_installer() {
        let text = unit(
            Path::new("/home/me/my bin/quadratique"),
            &[("XDG_DATA_HOME", "/home/me/100%$data\"".to_owned())],
        );

        assert_eq!(
            text,
            "[Unit]\nDescription=Quadratique server\n\n[Service]\nExecStart=\"/home/me/my bin/quadratique\" serve --take-over\nEnvironment=\"XDG_DATA_HOME=/home/me/100%%$$data\\\"\"\nRestart=on-failure\nRestartPreventExitStatus=5\n\n[Install]\nWantedBy=default.target\n"
        );
    }

    #[test]
    fn the_agent_runs_this_binary_with_the_data_folder_of_the_installer() {
        let text = agent(
            Path::new("/Users/me/bin/quadratique"),
            &[("QUADRATIQUE_HOME", "/Users/me/q&a".to_owned())],
        );

        assert!(text.contains("<key>Label</key>\n  <string>quadratique.serve</string>"));
        assert!(text.contains(
            "<string>/Users/me/bin/quadratique</string>\n    <string>serve</string>\n    <string>--take-over</string>"
        ));
        assert!(
            text.contains("<key>QUADRATIQUE_HOME</key>\n    <string>/Users/me/q&amp;a</string>")
        );
        assert!(text.contains("<key>SuccessfulExit</key>\n    <false/>"));
    }
}
