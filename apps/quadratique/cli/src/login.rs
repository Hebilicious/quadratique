use std::time::{Duration, Instant};

use acid_cat_core::{CallFailure, Kind, Outcome};
use quadratique_server::catalog::AuthLoginInput;
use quadratique_server::domain::Binding;
use quadratique_server::git::remote::normalize_remote;
use quadratique_server::hosted_auth::NativeHttpClient;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::caller::{self, Target};
use crate::commands::{self, refused};
use crate::config::{self, RemoteWorkspace, WorkspaceEntry};

const MAX_DEVICE_EXPIRES_IN_SECS: u64 = 3600;
const MAX_DEVICE_INTERVAL_SECS: u64 = 60;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeviceStartResponse {
    device_code: String,
    user_code: String,
    verification_uri: String,
    verification_uri_complete: String,
    expires_in: u64,
    interval: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeviceApprovedUser {
    login: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeviceTokenSuccess {
    token: String,
    token_label: String,
    user: DeviceApprovedUser,
}

#[derive(Deserialize)]
struct DeviceTokenError {
    error: String,
}

struct ObtainedCredential {
    token: String,
    token_label: Option<String>,
    user: Option<String>,
}

pub async fn login(input: AuthLoginInput) -> Result<Value, CallFailure> {
    let url = config::normalize_workspace_url(&input.url)
        .map_err(|error| refused(Kind::InvalidInput, error.to_string()))?;

    let credential = if let Some(token_file) = input.token_file.as_deref() {
        read_token_file(std::path::Path::new(token_file))?
    } else {
        device_code_flow(&url, input.label.as_deref(), input.no_open.unwrap_or(false)).await?
    };

    let caller = caller::with_machine_id(
        caller::detect(Binding::Cli)
            .map_err(|error| refused(Kind::InvalidInput, error.to_string()))?,
    );
    let remotes = fetch_canonical_remotes(
        &caller,
        &RemoteWorkspace {
            url: url.clone(),
            token: credential.token.clone(),
        },
    )
    .await?;

    let saved = config::save_workspace(
        &url,
        WorkspaceEntry {
            token: credential.token,
            token_label: credential.token_label.clone(),
            user: credential.user.clone(),
            remotes: remotes.clone(),
        },
    )
    .map_err(|error| refused(Kind::Internal, error.to_string()))?;

    Ok(json!({
        "url": url,
        "user": credential.user,
        "tokenLabel": credential.token_label,
        "remotes": remotes,
        "configFile": saved,
    }))
}

fn read_token_file(path: &std::path::Path) -> Result<ObtainedCredential, CallFailure> {
    let raw = std::fs::read_to_string(path).map_err(|error| {
        refused(
            Kind::InvalidInput,
            format!("Cannot read token file {}: {error}", path.display()),
        )
    })?;
    let token = raw.trim().to_owned();
    if token.is_empty() {
        return Err(refused(
            Kind::InvalidInput,
            format!("Token file {} is empty.", path.display()),
        ));
    }
    Ok(ObtainedCredential {
        token,
        token_label: None,
        user: None,
    })
}

async fn device_code_flow(
    base_url: &str,
    label: Option<&str>,
    no_open: bool,
) -> Result<ObtainedCredential, CallFailure> {
    let http = NativeHttpClient::default();
    let start_body = match label {
        Some(label) => json!({ "label": label }).to_string(),
        None => "{}".to_owned(),
    };
    let (status, text) = http
        .post_json(&format!("{base_url}/auth/device"), &start_body)
        .await
        .map_err(|error| refused(Kind::Unavailable, error))?;
    if !status.is_success() {
        return Err(refused(
            Kind::Unavailable,
            format!("Device login start failed ({status}): {text}"),
        ));
    }
    let started: DeviceStartResponse = serde_json::from_str(&text).map_err(|error| {
        refused(
            Kind::Internal,
            format!("Invalid /auth/device response: {error}"),
        )
    })?;

    eprintln!(
        "Open {} and enter code: {}",
        started.verification_uri, started.user_code
    );
    if !no_open && commands::has_desktop() {
        let _ = commands::open_in_browser(&started.verification_uri_complete).await;
    }

    let (expires_in, mut interval_secs) = clamp_device_timing(started.expires_in, started.interval);
    let deadline = Instant::now()
        .checked_add(Duration::from_secs(expires_in))
        .ok_or_else(|| refused(Kind::Internal, "Device login expiration overflow."))?;
    let poll_url = format!("{base_url}/auth/device/token");
    let poll_body = json!({ "deviceCode": started.device_code }).to_string();

    loop {
        let Some(wait) = bounded_poll_wait(deadline, Instant::now(), interval_secs) else {
            return Err(refused(
                Kind::Unavailable,
                "Device login code expired before approval. Run `quadratique login` again.",
            ));
        };
        tokio::time::sleep(wait).await;

        let (poll_status, poll_text) = http
            .post_json(&poll_url, &poll_body)
            .await
            .map_err(|error| refused(Kind::Unavailable, error))?;

        if poll_status.is_success() {
            let ok: DeviceTokenSuccess = serde_json::from_str(&poll_text).map_err(|error| {
                refused(
                    Kind::Internal,
                    format!("Invalid /auth/device/token response: {error}"),
                )
            })?;
            return Ok(ObtainedCredential {
                token: ok.token,
                token_label: Some(ok.token_label),
                user: Some(ok.user.login),
            });
        }

        if let Ok(err) = serde_json::from_str::<DeviceTokenError>(&poll_text) {
            match err.error.as_str() {
                "authorization_pending" => continue,
                "slow_down" => {
                    interval_secs = interval_secs
                        .saturating_add(5)
                        .min(MAX_DEVICE_INTERVAL_SECS);
                    continue;
                }
                "access_denied" => {
                    return Err(refused(
                        Kind::Unavailable,
                        "Device login was denied in the browser.",
                    ));
                }
                "expired_token" => {
                    return Err(refused(
                        Kind::Unavailable,
                        "Device login code expired before approval. Run `quadratique login` again.",
                    ));
                }
                other => {
                    return Err(refused(
                        Kind::Unavailable,
                        format!("Device login failed: {other}"),
                    ));
                }
            }
        }

        return Err(refused(
            Kind::Unavailable,
            format!("Device token exchange failed ({poll_status}): {poll_text}"),
        ));
    }
}

pub async fn fetch_canonical_remotes(
    caller: &quadratique_server::domain::Caller,
    workspace: &RemoteWorkspace,
) -> Result<Vec<String>, CallFailure> {
    let client = caller::client(caller, &Target::Remote(workspace.clone()))
        .map_err(|error| refused(Kind::Internal, error))?;
    match client.invoke("project.list", &json!({})).await {
        Outcome::Value(value) => Ok(remotes_from_project_list(&value)),
        Outcome::Failure(failure) => Err(refused(Kind::Internal, failure.to_string())),
        Outcome::CallFailure(failure) => Err(failure),
    }
}

pub fn remotes_from_project_list(value: &Value) -> Vec<String> {
    value["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|project| project["remote"].as_str())
        .filter_map(normalize_remote)
        .collect()
}

pub async fn refresh_remote_cache(
    caller: &quadratique_server::domain::Caller,
    workspace: &RemoteWorkspace,
) -> Result<(), String> {
    let remotes = fetch_canonical_remotes(caller, workspace)
        .await
        .map_err(|error| error.message)?;
    config::update_workspace_remotes(&workspace.url, remotes).map_err(|error| error.to_string())
}

fn clamp_device_timing(expires_in: u64, interval_secs: u64) -> (u64, u64) {
    (
        expires_in.clamp(1, MAX_DEVICE_EXPIRES_IN_SECS),
        interval_secs.min(MAX_DEVICE_INTERVAL_SECS),
    )
}

fn bounded_poll_wait(deadline: Instant, now: Instant, interval_secs: u64) -> Option<Duration> {
    let remaining = deadline.checked_duration_since(now)?;
    if remaining.is_zero() {
        return None;
    }
    let raw = if interval_secs == 0 {
        Duration::from_millis(20)
    } else {
        Duration::from_secs(interval_secs) + Duration::from_millis(50)
    };
    Some(raw.min(remaining))
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{
        MAX_DEVICE_EXPIRES_IN_SECS, MAX_DEVICE_INTERVAL_SECS, bounded_poll_wait,
        clamp_device_timing,
    };

    #[test]
    fn device_timing_clamps_extreme_server_values_and_wait() {
        assert_eq!(
            clamp_device_timing(u64::MAX, u64::MAX),
            (MAX_DEVICE_EXPIRES_IN_SECS, MAX_DEVICE_INTERVAL_SECS)
        );
        assert_eq!(clamp_device_timing(0, 0), (1, 0));

        let now = Instant::now();
        let deadline = now + Duration::from_secs(2);
        assert_eq!(
            bounded_poll_wait(deadline, now, 60),
            Some(Duration::from_secs(2))
        );
        assert_eq!(bounded_poll_wait(deadline, deadline, 5), None);
    }
}
