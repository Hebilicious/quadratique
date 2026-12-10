use std::fmt;

use jiff::Timestamp;

use super::{format_utc_seconds, hash_secret, plus_seconds};
use crate::domain::{FIXED_ACTOR_NAMES, Principal};
use crate::store::backend::{Cells, SqlBackend, SqlValue, in_transaction, text_param};
use crate::store::error::StoreError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Admin,
    Member,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Admin => "admin",
            Role::Member => "member",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "admin" => Some(Role::Admin),
            "member" => Some(Role::Member),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserRecord {
    pub id: String,
    pub login: String,
    pub email: Option<String>,
    pub display_name: Option<String>,
    pub role: Role,
    pub created_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AllowlistEntry {
    pub login: String,
    pub role: Role,
    pub invited_by: Option<String>,
    pub created_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OAuthSessionRecord {
    pub id: String,
    pub user_id: String,
    pub created_at: String,
    pub expires_at: String,
    pub last_seen_at: String,
    pub user_agent: Option<String>,
    pub revoked_at: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthTokenRecord {
    pub id: String,
    pub user_id: Option<String>,
    pub label: String,
    pub created_at: String,
    pub expires_at: Option<String>,
    pub revoked_at: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedSession {
    pub user: UserRecord,
    pub session_id: String,
    pub expires_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedToken {
    pub principal: Principal,
    pub token: AuthTokenRecord,
    pub user: Option<UserRecord>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenScope<'a> {
    User(&'a str),
    Workspace,
    All,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedWsTicket {
    pub principal: Principal,
    pub session_id: Option<String>,
    pub token_id: Option<String>,
    pub actor_name: String,
    pub role: Option<Role>,
    pub auth_expires_at: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OAuthStateRecord {
    pub redirect_to: Option<String>,
    pub code_verifier: String,
}

#[derive(Clone, Debug)]
pub struct OAuthLogin<'a> {
    pub session_id: &'a str,
    pub raw_session_token: &'a str,
    pub new_user_id: &'a str,
    pub login: &'a str,
    pub email: Option<&'a str>,
    pub display_name: Option<&'a str>,
    pub user_agent: Option<&'a str>,
    pub now: Timestamp,
    pub expires_at: Timestamp,
}

#[derive(Clone, Debug)]
pub struct NewWsTicket<'a> {
    pub id: &'a str,
    pub raw_ticket: &'a str,
    pub principal: &'a Principal,
    pub session_id: Option<&'a str>,
    pub token_id: Option<&'a str>,
    pub actor_name: &'a str,
    pub now: Timestamp,
    pub expires_at: Timestamp,
}

#[derive(Clone, Debug)]
pub struct NewDeviceCode<'a> {
    pub raw_device_code: &'a str,
    pub user_code: &'a str,
    pub token_label: Option<&'a str>,
    pub interval_secs: i64,
    pub now: Timestamp,
    pub expires_at: Timestamp,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceCodeRecord {
    pub user_code: String,
    pub status: String,
    pub expires_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DevicePollOutcome {
    AuthorizationPending,
    SlowDown,
    AccessDenied,
    ExpiredToken,
    Approved {
        token: Box<AuthTokenRecord>,
        user: Box<UserRecord>,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RevocationEffect {
    pub session_ids: Vec<String>,
    pub token_ids: Vec<String>,
    pub principal_ids: Vec<String>,
}

impl RevocationEffect {
    pub fn tags(&self) -> Vec<String> {
        let mut out = Vec::with_capacity(
            self.session_ids.len() + self.token_ids.len() + self.principal_ids.len(),
        );
        for id in &self.session_ids {
            out.push(format!("session:{id}"));
        }
        for id in &self.token_ids {
            out.push(format!("token:{id}"));
        }
        for id in &self.principal_ids {
            out.push(format!("user:{id}"));
        }
        out
    }
}

#[derive(Debug)]
pub enum AuthError {
    Store(StoreError),
    NotFound(String),
    Conflict(String),
    Forbidden(String),
    BadInput(String),
    TooManyRequests,
}

impl fmt::Display for AuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AuthError::Store(e) => write!(f, "{e}"),
            AuthError::TooManyRequests => f.write_str("too many pending requests"),
            AuthError::NotFound(m)
            | AuthError::Conflict(m)
            | AuthError::Forbidden(m)
            | AuthError::BadInput(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for AuthError {}

impl From<StoreError> for AuthError {
    fn from(error: StoreError) -> Self {
        AuthError::Store(error)
    }
}

pub const BOOTSTRAP_TOKEN_ID: &str = "tok_bootstrap";
pub const BOOTSTRAP_TOKEN_LABEL: &str = "bootstrap";

const SESSION_LAST_SEEN_STEP_SECS: i64 = 60;
const MAX_PENDING_OAUTH_STATES: i64 = 1024;
const MAX_PENDING_DEVICE_CODES: i64 = 1024;
const MAX_TOKEN_LABEL_LEN: usize = 32;

pub fn normalize_user_code(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| !matches!(c, '-' | ' ' | '\t'))
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if cleaned.len() != 8 || !cleaned.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    Some(format!("{}-{}", &cleaned[..4], &cleaned[4..]))
}

pub struct AuthStore;

impl AuthStore {
    pub fn role_for_token(token_id: &str, user_role: Option<Role>) -> Option<Role> {
        if token_id == BOOTSTRAP_TOKEN_ID {
            Some(Role::Admin)
        } else {
            user_role
        }
    }

    fn invalidate_token_ws_tickets(
        tx: &dyn SqlBackend,
        token_id: &str,
        now_str: &str,
    ) -> Result<(), AuthError> {
        tx.execute(
            "UPDATE ws_tickets SET used_at = ?2 WHERE token_id = ?1 AND used_at IS NULL",
            &[SqlValue::from(token_id), SqlValue::from(now_str)],
        )?;
        Ok(())
    }

    pub fn bootstrap_admin(
        backend: &dyn SqlBackend,
        admin_login: &str,
        now: Timestamp,
    ) -> Result<(), AuthError> {
        let login = normalize_login(admin_login)?;
        let now_str = format_utc_seconds(now);
        in_transaction(backend, |tx| {
            let users_count = tx
                .query_one("SELECT count(*) FROM users", &[])?
                .map(|r| Cells(&r).int(0))
                .unwrap_or(0);
            let allowlist_admins = tx
                .query_one("SELECT count(*) FROM allowlist WHERE role = 'admin'", &[])?
                .map(|r| Cells(&r).int(0))
                .unwrap_or(0);
            if users_count == 0 && allowlist_admins == 0 {
                tx.execute(
                    "INSERT INTO allowlist (login, role, invited_by, created_at)
                     VALUES (?1, 'admin', NULL, ?2)
                     ON CONFLICT (login) DO UPDATE SET role = 'admin'",
                    &[SqlValue::from(login), SqlValue::from(now_str)],
                )?;
            }
            Ok(())
        })
    }

    pub fn sync_bootstrap_token(
        backend: &dyn SqlBackend,
        raw_token: Option<&str>,
        now: Timestamp,
    ) -> Result<(), AuthError> {
        let now_str = format_utc_seconds(now);
        let token = raw_token.map(str::trim).filter(|s| !s.is_empty());
        in_transaction(backend, |tx| {
            let Some(raw) = token else {
                tx.execute(
                    "UPDATE auth_tokens SET revoked_at = ?1 WHERE id = ?2 AND revoked_at IS NULL",
                    &[
                        SqlValue::from(now_str.as_str()),
                        SqlValue::from(BOOTSTRAP_TOKEN_ID),
                    ],
                )?;
                Self::invalidate_token_ws_tickets(tx, BOOTSTRAP_TOKEN_ID, &now_str)?;
                return Ok(());
            };
            let token_hash = hash_secret(raw);
            let unchanged = tx
                .query_one(
                    "SELECT 1 FROM auth_tokens
                     WHERE id = ?1 AND token_hash = ?2 AND revoked_at IS NULL AND expires_at IS NULL",
                    &[
                        SqlValue::from(BOOTSTRAP_TOKEN_ID),
                        SqlValue::from(token_hash.as_str()),
                    ],
                )?
                .is_some();
            if unchanged {
                return Ok(());
            }
            if tx
                .query_one(
                    "SELECT 1 FROM auth_tokens WHERE token_hash = ?1 AND id != ?2",
                    &[
                        SqlValue::from(token_hash.as_str()),
                        SqlValue::from(BOOTSTRAP_TOKEN_ID),
                    ],
                )?
                .is_some()
            {
                return Err(AuthError::Conflict(
                    "bootstrap token matches an existing token".into(),
                ));
            }
            tx.execute(
                "UPDATE auth_tokens SET revoked_at = ?1
                 WHERE user_id IS NULL AND label = ?2 AND id != ?3 AND revoked_at IS NULL",
                &[
                    SqlValue::from(now_str.as_str()),
                    SqlValue::from(BOOTSTRAP_TOKEN_LABEL),
                    SqlValue::from(BOOTSTRAP_TOKEN_ID),
                ],
            )?;
            tx.execute(
                "INSERT INTO auth_tokens (id, user_id, label, token_hash, created_at, expires_at, revoked_at)
                 VALUES (?1, NULL, ?2, ?3, ?4, NULL, NULL)
                 ON CONFLICT(id) DO UPDATE SET
                   user_id = NULL,
                   label = excluded.label,
                   token_hash = excluded.token_hash,
                   created_at = excluded.created_at,
                   expires_at = NULL,
                   revoked_at = NULL",
                &[
                    SqlValue::from(BOOTSTRAP_TOKEN_ID),
                    SqlValue::from(BOOTSTRAP_TOKEN_LABEL),
                    SqlValue::from(token_hash),
                    SqlValue::from(now_str.as_str()),
                ],
            )?;
            Self::invalidate_token_ws_tickets(tx, BOOTSTRAP_TOKEN_ID, &now_str)?;
            Ok(())
        })
    }

    pub fn ensure_cf_access_user(
        backend: &dyn SqlBackend,
        candidate_user_id: &str,
        login_or_email: &str,
        email: Option<&str>,
        display_name: Option<&str>,
        now: Timestamp,
    ) -> Result<UserRecord, AuthError> {
        let login = normalize_login(login_or_email)?;
        let now_str = format_utc_seconds(now);
        in_transaction(backend, |tx| {
            let allowlist_role = lookup_allowlist_role(tx, &login)?;
            let existing = find_user_by_login_or_id(tx, candidate_user_id, &login)?;
            let role = allowlist_role.unwrap_or(match &existing {
                Some(user) => user.role,
                None => {
                    let users_count = tx
                        .query_one("SELECT count(*) FROM users", &[])?
                        .map(|r| Cells(&r).int(0))
                        .unwrap_or(0);
                    let allowlist_admins = tx
                        .query_one("SELECT count(*) FROM allowlist WHERE role = 'admin'", &[])?
                        .map(|r| Cells(&r).int(0))
                        .unwrap_or(0);
                    if users_count == 0 && allowlist_admins == 0 {
                        Role::Admin
                    } else {
                        Role::Member
                    }
                }
            });
            let user_id = upsert_user(
                tx,
                UpsertUser {
                    existing_id: existing.as_ref().map(|u| u.id.as_str()),
                    new_id: candidate_user_id,
                    login: &login,
                    email,
                    display_name,
                    role,
                    now_str: &now_str,
                },
            )?;
            get_user_by_id(tx, &user_id)?
                .ok_or_else(|| AuthError::NotFound("inserted user missing".into()))
        })
    }

    pub fn store_oauth_state(
        backend: &dyn SqlBackend,
        state: &str,
        redirect_to: Option<&str>,
        code_verifier: &str,
        now: Timestamp,
        expires_at: Timestamp,
    ) -> Result<(), AuthError> {
        let state_hash = hash_secret(state);
        let now_str = format_utc_seconds(now);
        let exp_str = format_utc_seconds(expires_at);
        in_transaction(backend, |tx| {
            prune_expiring(
                tx,
                "oauth_states",
                "state_hash",
                &now_str,
                MAX_PENDING_OAUTH_STATES,
            )?;
            tx.execute(
                "INSERT INTO oauth_states (state_hash, redirect_to, code_verifier, expires_at)
                 VALUES (?1, ?2, ?3, ?4)",
                &[
                    SqlValue::from(state_hash),
                    text_param(redirect_to),
                    SqlValue::from(code_verifier),
                    SqlValue::from(exp_str),
                ],
            )?;
            Ok(())
        })
    }

    pub fn consume_oauth_state(
        backend: &dyn SqlBackend,
        state: &str,
        now: Timestamp,
    ) -> Result<OAuthStateRecord, AuthError> {
        let state_hash = hash_secret(state);
        let now_str = format_utc_seconds(now);
        in_transaction(backend, |tx| {
            let row = tx
                .query_one(
                    "SELECT redirect_to, code_verifier
                     FROM oauth_states
                     WHERE state_hash = ?1 AND expires_at > ?2",
                    &[SqlValue::from(state_hash.as_str()), SqlValue::from(now_str)],
                )?
                .ok_or_else(|| AuthError::Forbidden("invalid or expired OAuth state".into()))?;
            let deleted = tx.execute(
                "DELETE FROM oauth_states WHERE state_hash = ?1",
                &[SqlValue::from(state_hash.as_str())],
            )?;
            if deleted != 1 {
                return Err(AuthError::Forbidden("OAuth state already used".into()));
            }
            let cells = Cells(&row);
            Ok(OAuthStateRecord {
                redirect_to: cells.opt_text(0),
                code_verifier: cells.text(1),
            })
        })
    }

    pub fn complete_oauth_login(
        backend: &dyn SqlBackend,
        params: OAuthLogin<'_>,
    ) -> Result<(UserRecord, OAuthSessionRecord), AuthError> {
        let login = normalize_login(params.login)?;
        let token_hash = hash_secret(params.raw_session_token);
        let now_str = format_utc_seconds(params.now);
        let exp_str = format_utc_seconds(params.expires_at);
        in_transaction(backend, |tx| {
            let role = lookup_allowlist_role(tx, &login)?
                .ok_or_else(|| AuthError::Forbidden(format!("{login} is not on the allowlist")))?;
            let existing = find_user_by_login(tx, &login)?;
            let user_id = upsert_user(
                tx,
                UpsertUser {
                    existing_id: existing.as_ref().map(|u| u.id.as_str()),
                    new_id: params.new_user_id,
                    login: &login,
                    email: params.email,
                    display_name: params.display_name,
                    role,
                    now_str: &now_str,
                },
            )?;
            tx.execute(
                "INSERT INTO oauth_sessions (id, user_id, token_hash, created_at, expires_at, last_seen_at, user_agent, revoked_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?4, ?6, NULL)",
                &[
                    SqlValue::from(params.session_id),
                    SqlValue::from(user_id.as_str()),
                    SqlValue::from(token_hash),
                    SqlValue::from(now_str.as_str()),
                    SqlValue::from(exp_str.as_str()),
                    text_param(params.user_agent),
                ],
            )?;
            let user = get_user_by_id(tx, &user_id)?
                .ok_or_else(|| AuthError::NotFound("user missing".into()))?;
            let session = OAuthSessionRecord {
                id: params.session_id.to_owned(),
                user_id,
                created_at: now_str.clone(),
                expires_at: exp_str,
                last_seen_at: now_str,
                user_agent: params.user_agent.map(str::to_owned),
                revoked_at: None,
            };
            Ok((user, session))
        })
    }

    pub fn verify_oauth_session(
        backend: &dyn SqlBackend,
        raw_session_token: &str,
        now: Timestamp,
    ) -> Result<Option<(VerifiedSession, bool)>, AuthError> {
        let token_hash = hash_secret(raw_session_token);
        let now_str = format_utc_seconds(now);
        let touch_before = format_utc_seconds(plus_seconds(now, -SESSION_LAST_SEEN_STEP_SECS));
        let row = backend.query_one(
            "SELECT s.id, s.last_seen_at, s.expires_at, u.id, u.login, u.email, u.display_name, u.role, u.created_at
             FROM oauth_sessions s
             JOIN users u ON u.id = s.user_id
             WHERE s.token_hash = ?1 AND s.revoked_at IS NULL AND s.expires_at > ?2",
            &[SqlValue::from(token_hash), SqlValue::from(now_str)],
        )?;
        let Some(row) = row else {
            return Ok(None);
        };
        let cells = Cells(&row);
        let session_id = cells.text(0);
        let last_seen_at = cells.text(1);
        let expires_at = cells.text(2);
        let user = user_from_cells(&cells, 3)?;
        let needs_touch = last_seen_at < touch_before;
        Ok(Some((
            VerifiedSession {
                user,
                session_id,
                expires_at,
            },
            needs_touch,
        )))
    }

    pub fn touch_oauth_session(
        backend: &dyn SqlBackend,
        session_id: &str,
        now: Timestamp,
    ) -> Result<(), AuthError> {
        let now_str = format_utc_seconds(now);
        in_transaction(backend, |tx| {
            tx.execute(
                "UPDATE oauth_sessions SET last_seen_at = ?2 WHERE id = ?1 AND revoked_at IS NULL",
                &[SqlValue::from(session_id), SqlValue::from(now_str)],
            )?;
            Ok(())
        })
    }

    pub fn logout_oauth_session(
        backend: &dyn SqlBackend,
        raw_session_token: &str,
        now: Timestamp,
    ) -> Result<RevocationEffect, AuthError> {
        let token_hash = hash_secret(raw_session_token);
        let now_str = format_utc_seconds(now);
        in_transaction(backend, |tx| {
            let Some(row) = tx.query_one(
                "SELECT id FROM oauth_sessions WHERE token_hash = ?1 AND revoked_at IS NULL",
                &[SqlValue::from(token_hash)],
            )?
            else {
                return Ok(RevocationEffect::default());
            };
            let id = Cells(&row).text(0);
            tx.execute(
                "UPDATE oauth_sessions SET revoked_at = ?2 WHERE id = ?1 AND revoked_at IS NULL",
                &[SqlValue::from(id.as_str()), SqlValue::from(now_str)],
            )?;
            Ok(RevocationEffect {
                session_ids: vec![id],
                ..RevocationEffect::default()
            })
        })
    }

    pub fn list_oauth_sessions(
        backend: &dyn SqlBackend,
        user_id: &str,
        now: Timestamp,
    ) -> Result<Vec<OAuthSessionRecord>, AuthError> {
        let now_str = format_utc_seconds(now);
        let rows = backend.query(
            "SELECT id, user_id, created_at, expires_at, last_seen_at, user_agent, revoked_at
             FROM oauth_sessions
             WHERE user_id = ?1 AND revoked_at IS NULL AND expires_at > ?2
             ORDER BY created_at DESC, id DESC",
            &[SqlValue::from(user_id), SqlValue::from(now_str)],
        )?;
        Ok(rows
            .iter()
            .map(|row| {
                let cells = Cells(row);
                OAuthSessionRecord {
                    id: cells.text(0),
                    user_id: cells.text(1),
                    created_at: cells.text(2),
                    expires_at: cells.text(3),
                    last_seen_at: cells.text(4),
                    user_agent: cells.opt_text(5),
                    revoked_at: cells.opt_text(6),
                }
            })
            .collect())
    }

    pub fn revoke_oauth_session(
        backend: &dyn SqlBackend,
        owner_user_id: Option<&str>,
        session_id: &str,
        now: Timestamp,
    ) -> Result<(RevocationEffect, bool), AuthError> {
        let now_str = format_utc_seconds(now);
        in_transaction(backend, |tx| {
            let row = match owner_user_id {
                Some(uid) => tx.query_one(
                    "SELECT revoked_at FROM oauth_sessions WHERE id = ?1 AND user_id = ?2",
                    &[SqlValue::from(session_id), SqlValue::from(uid)],
                )?,
                None => tx.query_one(
                    "SELECT revoked_at FROM oauth_sessions WHERE id = ?1",
                    &[SqlValue::from(session_id)],
                )?,
            };
            let Some(row) = row else {
                return Err(AuthError::NotFound(format!(
                    "session {session_id} not found"
                )));
            };
            if Cells(&row).opt_text(0).is_some() {
                return Ok((RevocationEffect::default(), false));
            }
            tx.execute(
                "UPDATE oauth_sessions SET revoked_at = ?2 WHERE id = ?1 AND revoked_at IS NULL",
                &[SqlValue::from(session_id), SqlValue::from(now_str.as_str())],
            )?;
            tx.execute(
                "UPDATE ws_tickets SET used_at = ?2 WHERE session_id = ?1 AND used_at IS NULL",
                &[SqlValue::from(session_id), SqlValue::from(now_str)],
            )?;
            Ok((
                RevocationEffect {
                    session_ids: vec![session_id.to_owned()],
                    ..RevocationEffect::default()
                },
                true,
            ))
        })
    }

    pub fn create_token(
        backend: &dyn SqlBackend,
        id: &str,
        user_id: Option<&str>,
        label: &str,
        raw_token: &str,
        now: Timestamp,
        expires_at: Option<Timestamp>,
    ) -> Result<AuthTokenRecord, AuthError> {
        let label = label.trim();
        if label.is_empty() {
            return Err(AuthError::BadInput("token label cannot be blank".into()));
        }
        let now_str = format_utc_seconds(now);
        let exp_str = expires_at.map(format_utc_seconds);
        in_transaction(backend, |tx| {
            if let Some(uid) = user_id
                && get_user_by_id(tx, uid)?.is_none()
            {
                return Err(AuthError::NotFound(format!("unknown user {uid}")));
            }
            let clash = tx.query_one(
                "SELECT 1 FROM auth_tokens
                 WHERE coalesce(user_id, '') = coalesce(?1, '') AND label = ?2 AND revoked_at IS NULL",
                &[text_param(user_id), SqlValue::from(label)],
            )?;
            if clash.is_some() {
                return Err(AuthError::Conflict(format!(
                    "an active token named {label:?} already exists"
                )));
            }
            insert_token_row(
                tx,
                id,
                user_id,
                label,
                raw_token,
                &now_str,
                exp_str.as_deref(),
            )
        })
    }

    pub fn create_device_code(
        backend: &dyn SqlBackend,
        params: NewDeviceCode<'_>,
    ) -> Result<DeviceCodeRecord, AuthError> {
        let user_code = normalize_user_code(params.user_code)
            .ok_or_else(|| AuthError::BadInput("invalid device user code".into()))?;
        let code_hash = hash_secret(params.raw_device_code);
        let now_str = format_utc_seconds(params.now);
        let exp_str = format_utc_seconds(params.expires_at);
        let interval = params.interval_secs.max(0);
        in_transaction(backend, |tx| {
            tx.execute(
                "DELETE FROM device_codes WHERE expires_at <= ?1",
                &[SqlValue::from(now_str.as_str())],
            )?;
            let pending = tx
                .query_one("SELECT count(*) FROM device_codes", &[])?
                .map(|r| Cells(&r).int(0))
                .unwrap_or(0);
            if pending >= MAX_PENDING_DEVICE_CODES {
                return Err(AuthError::TooManyRequests);
            }
            let clash = tx.query_one(
                "SELECT 1 FROM device_codes WHERE user_code = ?1",
                &[SqlValue::from(user_code.as_str())],
            )?;
            if clash.is_some() {
                return Err(AuthError::Conflict("user code already exists".into()));
            }
            tx.execute(
                "INSERT INTO device_codes (device_code_hash, user_code, status, user_id, token_label, interval_secs, last_polled_at, created_at, expires_at)
                 VALUES (?1, ?2, 'pending', NULL, ?3, ?4, NULL, ?5, ?6)",
                &[
                    SqlValue::from(code_hash),
                    SqlValue::from(user_code.as_str()),
                    text_param(params.token_label),
                    SqlValue::from(interval),
                    SqlValue::from(now_str),
                    SqlValue::from(exp_str.as_str()),
                ],
            )?;
            Ok(DeviceCodeRecord {
                user_code,
                status: "pending".into(),
                expires_at: exp_str,
            })
        })
    }

    pub fn find_pending_device_code(
        backend: &dyn SqlBackend,
        user_code: &str,
        now: Timestamp,
    ) -> Result<Option<DeviceCodeRecord>, AuthError> {
        let Some(normalized) = normalize_user_code(user_code) else {
            return Ok(None);
        };
        let now_str = format_utc_seconds(now);
        let row = backend.query_one(
            "SELECT user_code, status, expires_at
             FROM device_codes
             WHERE user_code = ?1 AND status = 'pending' AND expires_at > ?2",
            &[SqlValue::from(normalized), SqlValue::from(now_str)],
        )?;
        Ok(row.map(|r| {
            let cells = Cells(&r);
            DeviceCodeRecord {
                user_code: cells.text(0),
                status: cells.text(1),
                expires_at: cells.text(2),
            }
        }))
    }

    pub fn decide_device_code(
        backend: &dyn SqlBackend,
        user_code: &str,
        user_id: &str,
        approve: bool,
        now: Timestamp,
    ) -> Result<bool, AuthError> {
        let Some(normalized) = normalize_user_code(user_code) else {
            return Ok(false);
        };
        let now_str = format_utc_seconds(now);
        let next_status = if approve { "approved" } else { "denied" };
        in_transaction(backend, |tx| {
            if get_user_by_id(tx, user_id)?.is_none() {
                return Err(AuthError::NotFound(format!("unknown user {user_id}")));
            }
            let updated = tx.execute(
                "UPDATE device_codes
                 SET status = ?1, user_id = ?2
                 WHERE user_code = ?3 AND status = 'pending' AND expires_at > ?4",
                &[
                    SqlValue::from(next_status),
                    SqlValue::from(user_id),
                    SqlValue::from(normalized),
                    SqlValue::from(now_str),
                ],
            )?;
            Ok(updated == 1)
        })
    }

    pub fn exchange_device_code(
        backend: &dyn SqlBackend,
        raw_device_code: &str,
        token_id: &str,
        raw_token: &str,
        default_label: &str,
        now: Timestamp,
    ) -> Result<DevicePollOutcome, AuthError> {
        let code_hash = hash_secret(raw_device_code);
        let now_str = format_utc_seconds(now);
        in_transaction(backend, |tx| {
            let Some(row) = tx.query_one(
                "SELECT status, user_id, token_label, interval_secs, last_polled_at, expires_at
                 FROM device_codes
                 WHERE device_code_hash = ?1",
                &[SqlValue::from(code_hash.as_str())],
            )?
            else {
                return Ok(DevicePollOutcome::ExpiredToken);
            };
            let cells = Cells(&row);
            let status = cells.text(0);
            let user_id = cells.opt_text(1);
            let requested_label = cells.opt_text(2);
            let interval_secs = cells.int(3);
            let last_polled_at = cells.opt_text(4);
            let expires_at = cells.text(5);

            if expires_at <= now_str {
                tx.execute(
                    "DELETE FROM device_codes WHERE device_code_hash = ?1",
                    &[SqlValue::from(code_hash.as_str())],
                )?;
                return Ok(DevicePollOutcome::ExpiredToken);
            }

            match status.as_str() {
                "denied" => {
                    tx.execute(
                        "DELETE FROM device_codes WHERE device_code_hash = ?1",
                        &[SqlValue::from(code_hash.as_str())],
                    )?;
                    Ok(DevicePollOutcome::AccessDenied)
                }
                "pending" => {
                    let threshold = format_utc_seconds(plus_seconds(now, -interval_secs));
                    let too_fast = interval_secs > 0
                        && last_polled_at
                            .as_deref()
                            .is_some_and(|last| last > threshold.as_str());
                    let next_interval = if too_fast {
                        (interval_secs + 5).min(60)
                    } else {
                        interval_secs
                    };
                    tx.execute(
                        "UPDATE device_codes SET interval_secs = ?2, last_polled_at = ?3 WHERE device_code_hash = ?1",
                        &[
                            SqlValue::from(code_hash.as_str()),
                            SqlValue::from(next_interval),
                            SqlValue::from(now_str.as_str()),
                        ],
                    )?;
                    if too_fast {
                        Ok(DevicePollOutcome::SlowDown)
                    } else {
                        Ok(DevicePollOutcome::AuthorizationPending)
                    }
                }
                "approved" => {
                    let deleted = tx.execute(
                        "DELETE FROM device_codes WHERE device_code_hash = ?1 AND status = 'approved'",
                        &[SqlValue::from(code_hash.as_str())],
                    )?;
                    if deleted != 1 {
                        return Ok(DevicePollOutcome::ExpiredToken);
                    }
                    let Some(uid) = user_id else {
                        return Ok(DevicePollOutcome::AccessDenied);
                    };
                    let Some(user) = get_user_by_id(tx, &uid)? else {
                        return Ok(DevicePollOutcome::AccessDenied);
                    };
                    let desired = requested_label
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty() && !FIXED_ACTOR_NAMES.contains(s))
                        .unwrap_or(default_label);
                    let label = unique_user_token_label(tx, &uid, desired)?;
                    let token = insert_token_row(
                        tx,
                        token_id,
                        Some(&uid),
                        &label,
                        raw_token,
                        &now_str,
                        None,
                    )?;
                    Ok(DevicePollOutcome::Approved {
                        token: Box::new(token),
                        user: Box::new(user),
                    })
                }
                _ => Ok(DevicePollOutcome::ExpiredToken),
            }
        })
    }

    pub fn verify_token(
        backend: &dyn SqlBackend,
        raw_token: &str,
        now: Timestamp,
    ) -> Result<Option<VerifiedToken>, AuthError> {
        let token_hash = hash_secret(raw_token);
        let now_str = format_utc_seconds(now);
        let row = backend.query_one(
            &format!(
                "SELECT {AUTH_TOKEN_COLUMNS}
                 FROM auth_tokens
                 WHERE token_hash = ?1 AND revoked_at IS NULL AND (expires_at IS NULL OR expires_at > ?2)"
            ),
            &[SqlValue::from(token_hash), SqlValue::from(now_str)],
        )?;
        let Some(row) = row else {
            return Ok(None);
        };
        let token = auth_token_from_cells(&Cells(&row));
        let user = if let Some(uid) = token.user_id.as_deref() {
            let Some(user) = get_user_by_id(backend, uid)? else {
                return Ok(None);
            };
            Some(user)
        } else {
            None
        };
        let principal = match &user {
            Some(user) => Principal::User {
                id: user.id.clone(),
            },
            None => Principal::Token {
                id: token.id.clone(),
            },
        };
        Ok(Some(VerifiedToken {
            principal,
            token,
            user,
        }))
    }

    pub fn list_tokens(
        backend: &dyn SqlBackend,
        scope: TokenScope<'_>,
        active_only: bool,
    ) -> Result<Vec<AuthTokenRecord>, AuthError> {
        let mut conditions = Vec::new();
        let mut params = Vec::new();
        match scope {
            TokenScope::User(uid) => {
                params.push(SqlValue::from(uid));
                conditions.push("user_id = ?1");
            }
            TokenScope::Workspace => conditions.push("user_id IS NULL"),
            TokenScope::All => {}
        }
        if active_only {
            conditions.push("revoked_at IS NULL");
        }
        let where_clause = if conditions.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", conditions.join(" AND "))
        };
        let sql = format!(
            "SELECT {AUTH_TOKEN_COLUMNS} FROM auth_tokens {where_clause} ORDER BY created_at DESC, id DESC"
        );
        let rows = backend.query(&sql, &params)?;
        Ok(rows
            .iter()
            .map(|r| auth_token_from_cells(&Cells(r)))
            .collect())
    }

    pub fn revoke_token(
        backend: &dyn SqlBackend,
        token_id_or_label: &str,
        scope: TokenScope<'_>,
        now: Timestamp,
    ) -> Result<(RevocationEffect, bool), AuthError> {
        let now_str = format_utc_seconds(now);
        in_transaction(backend, |tx| {
            let row = match scope {
                TokenScope::User(uid) => tx.query_one(
                    "SELECT id, revoked_at FROM auth_tokens
                     WHERE user_id = ?1 AND (id = ?2 OR label = ?2)
                     ORDER BY (revoked_at IS NOT NULL) ASC, created_at DESC, id DESC
                     LIMIT 1",
                    &[SqlValue::from(uid), SqlValue::from(token_id_or_label)],
                )?,
                TokenScope::Workspace => tx.query_one(
                    "SELECT id, revoked_at FROM auth_tokens
                     WHERE user_id IS NULL AND (id = ?1 OR label = ?1)
                     ORDER BY (revoked_at IS NOT NULL) ASC, created_at DESC, id DESC
                     LIMIT 1",
                    &[SqlValue::from(token_id_or_label)],
                )?,
                TokenScope::All => tx.query_one(
                    "SELECT id, revoked_at FROM auth_tokens
                     WHERE id = ?1 OR (user_id IS NULL AND label = ?1)
                     ORDER BY (revoked_at IS NOT NULL) ASC, created_at DESC, id DESC
                     LIMIT 1",
                    &[SqlValue::from(token_id_or_label)],
                )?,
            };
            let Some(row) = row else {
                return Err(AuthError::NotFound(format!(
                    "token {token_id_or_label} not found"
                )));
            };
            let cells = Cells(&row);
            let id = cells.text(0);
            if cells.opt_text(1).is_some() {
                return Ok((RevocationEffect::default(), false));
            }
            tx.execute(
                "UPDATE auth_tokens SET revoked_at = ?2 WHERE id = ?1 AND revoked_at IS NULL",
                &[
                    SqlValue::from(id.as_str()),
                    SqlValue::from(now_str.as_str()),
                ],
            )?;
            Self::invalidate_token_ws_tickets(tx, &id, &now_str)?;
            Ok((
                RevocationEffect {
                    token_ids: vec![id],
                    ..RevocationEffect::default()
                },
                true,
            ))
        })
    }

    pub fn issue_ws_ticket(
        backend: &dyn SqlBackend,
        ticket: NewWsTicket<'_>,
    ) -> Result<(), AuthError> {
        let token_hash = hash_secret(ticket.raw_ticket);
        let kind = ticket.principal.kind();
        let principal_id = ticket.principal.id();
        let now_str = format_utc_seconds(ticket.now);
        let exp_str = format_utc_seconds(ticket.expires_at);
        in_transaction(backend, |tx| {
            tx.execute(
                "DELETE FROM ws_tickets WHERE expires_at <= ?1",
                &[SqlValue::from(now_str.as_str())],
            )?;
            tx.execute(
                "INSERT INTO ws_tickets (id, token_hash, principal_kind, principal_id, session_id, token_id, actor_name, expires_at, used_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL)",
                &[
                    SqlValue::from(ticket.id),
                    SqlValue::from(token_hash),
                    SqlValue::from(kind),
                    SqlValue::from(principal_id),
                    text_param(ticket.session_id),
                    text_param(ticket.token_id),
                    SqlValue::from(ticket.actor_name),
                    SqlValue::from(exp_str),
                ],
            )?;
            Ok(())
        })
    }

    pub fn consume_ws_ticket(
        backend: &dyn SqlBackend,
        raw_ticket: &str,
        now: Timestamp,
    ) -> Result<Option<VerifiedWsTicket>, AuthError> {
        let token_hash = hash_secret(raw_ticket);
        let now_str = format_utc_seconds(now);
        in_transaction(backend, |tx| {
            let Some(row) = tx.query_one(
                "SELECT id, principal_kind, principal_id, session_id, token_id, actor_name
                 FROM ws_tickets
                 WHERE token_hash = ?1 AND used_at IS NULL AND expires_at > ?2",
                &[SqlValue::from(token_hash), SqlValue::from(now_str.as_str())],
            )?
            else {
                return Ok(None);
            };
            let cells = Cells(&row);
            let id = cells.text(0);
            let kind = cells.text(1);
            let principal_id = cells.text(2);
            let session_id = cells.opt_text(3);
            let token_id = cells.opt_text(4);
            let actor_name = cells.text(5);

            let mut auth_expires_at: Option<String> = None;
            if let Some(sid) = session_id.as_deref() {
                let Some(sess_row) = tx.query_one(
                    "SELECT expires_at FROM oauth_sessions
                     WHERE id = ?1 AND revoked_at IS NULL AND expires_at > ?2",
                    &[SqlValue::from(sid), SqlValue::from(now_str.as_str())],
                )?
                else {
                    return Ok(None);
                };
                auth_expires_at = Some(Cells(&sess_row).text(0));
            }

            if let Some(tid) = token_id.as_deref() {
                let Some(tok_row) = tx.query_one(
                    "SELECT expires_at FROM auth_tokens
                     WHERE id = ?1 AND revoked_at IS NULL AND (expires_at IS NULL OR expires_at > ?2)",
                    &[SqlValue::from(tid), SqlValue::from(now_str.as_str())],
                )?
                else {
                    return Ok(None);
                };
                if auth_expires_at.is_none() {
                    auth_expires_at = Cells(&tok_row).opt_text(0);
                }
            }

            let user_role = if kind == "user" {
                let Some(user) = get_user_by_id(tx, &principal_id)? else {
                    return Ok(None);
                };
                Some(user.role)
            } else {
                None
            };
            let role = match token_id.as_deref() {
                Some(tid) => Self::role_for_token(tid, user_role),
                None => user_role,
            };

            let updated = tx.execute(
                "UPDATE ws_tickets SET used_at = ?2 WHERE id = ?1 AND used_at IS NULL",
                &[SqlValue::from(id), SqlValue::from(now_str)],
            )?;
            if updated != 1 {
                return Ok(None);
            }

            let Some(principal) = Principal::from_parts(&kind, principal_id) else {
                return Ok(None);
            };
            Ok(Some(VerifiedWsTicket {
                principal,
                session_id,
                token_id,
                actor_name,
                role,
                auth_expires_at,
            }))
        })
    }

    pub fn list_allowlist(backend: &dyn SqlBackend) -> Result<Vec<AllowlistEntry>, AuthError> {
        let rows = backend.query(
            "SELECT login, role, invited_by, created_at FROM allowlist ORDER BY login",
            &[],
        )?;
        rows.iter()
            .map(|r| {
                let c = Cells(r);
                Ok(AllowlistEntry {
                    login: c.text(0),
                    role: parse_allowlist_role(&c.text(1))?,
                    invited_by: c.opt_text(2),
                    created_at: c.text(3),
                })
            })
            .collect()
    }

    pub fn add_allowlist(
        backend: &dyn SqlBackend,
        login: &str,
        role: Role,
        invited_by: Option<&str>,
        now: Timestamp,
    ) -> Result<AllowlistEntry, AuthError> {
        let login = normalize_login(login)?;
        let now_str = format_utc_seconds(now);
        in_transaction(backend, |tx| {
            tx.execute(
                "INSERT INTO allowlist (login, role, invited_by, created_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (login) DO UPDATE SET role = excluded.role, invited_by = excluded.invited_by",
                &[
                    SqlValue::from(login.as_str()),
                    SqlValue::from(role.as_str()),
                    text_param(invited_by),
                    SqlValue::from(now_str.as_str()),
                ],
            )?;
            tx.execute(
                "UPDATE users SET role = ?2 WHERE lower(login) = lower(?1)",
                &[
                    SqlValue::from(login.as_str()),
                    SqlValue::from(role.as_str()),
                ],
            )?;
            Ok(AllowlistEntry {
                login,
                role,
                invited_by: invited_by.map(str::to_owned),
                created_at: now_str,
            })
        })
    }

    pub fn remove_allowlist(
        backend: &dyn SqlBackend,
        login: &str,
        now: Timestamp,
    ) -> Result<RevocationEffect, AuthError> {
        let login = normalize_login(login)?;
        let now_str = format_utc_seconds(now);
        in_transaction(backend, |tx| {
            let deleted = tx.execute(
                "DELETE FROM allowlist WHERE lower(login) = lower(?1)",
                &[SqlValue::from(login.as_str())],
            )?;
            let user = find_user_by_login(tx, &login)?;
            if deleted == 0 && user.is_none() {
                return Err(AuthError::NotFound(format!("{login} is not allowlisted")));
            }
            let Some(user) = user else {
                return Ok(RevocationEffect::default());
            };
            let session_rows = tx.query(
                "SELECT id FROM oauth_sessions WHERE user_id = ?1 AND revoked_at IS NULL",
                &[SqlValue::from(user.id.as_str())],
            )?;
            let session_ids: Vec<String> = session_rows.iter().map(|r| Cells(r).text(0)).collect();
            let token_rows = tx.query(
                "SELECT id FROM auth_tokens WHERE user_id = ?1 AND revoked_at IS NULL",
                &[SqlValue::from(user.id.as_str())],
            )?;
            let token_ids: Vec<String> = token_rows.iter().map(|r| Cells(r).text(0)).collect();

            tx.execute(
                "UPDATE users SET role = 'member' WHERE id = ?1",
                &[SqlValue::from(user.id.as_str())],
            )?;
            tx.execute(
                "UPDATE oauth_sessions SET revoked_at = ?2 WHERE user_id = ?1 AND revoked_at IS NULL",
                &[SqlValue::from(user.id.as_str()), SqlValue::from(now_str.as_str())],
            )?;
            tx.execute(
                "UPDATE auth_tokens SET revoked_at = ?2 WHERE user_id = ?1 AND revoked_at IS NULL",
                &[
                    SqlValue::from(user.id.as_str()),
                    SqlValue::from(now_str.as_str()),
                ],
            )?;
            tx.execute(
                "UPDATE ws_tickets SET used_at = ?2
                 WHERE used_at IS NULL
                   AND ((principal_kind = 'user' AND principal_id = ?1)
                        OR token_id IN (SELECT id FROM auth_tokens WHERE user_id = ?1))",
                &[SqlValue::from(user.id.as_str()), SqlValue::from(now_str)],
            )?;
            tx.execute(
                "DELETE FROM device_codes WHERE user_id = ?1",
                &[SqlValue::from(user.id.as_str())],
            )?;
            Ok(RevocationEffect {
                session_ids,
                token_ids,
                principal_ids: vec![user.id],
            })
        })
    }

    pub fn list_users(backend: &dyn SqlBackend) -> Result<Vec<UserRecord>, AuthError> {
        let rows = backend.query(
            &format!("SELECT {USER_COLUMNS} FROM users ORDER BY created_at, id"),
            &[],
        )?;
        rows.iter().map(|r| user_from_cells(&Cells(r), 0)).collect()
    }
}

const USER_COLUMNS: &str = "id, login, email, display_name, role, created_at";
const AUTH_TOKEN_COLUMNS: &str = "id, user_id, label, created_at, expires_at, revoked_at";

fn prune_expiring(
    tx: &dyn SqlBackend,
    table: &str,
    key_col: &str,
    now_str: &str,
    max_rows: i64,
) -> Result<(), AuthError> {
    tx.execute(
        &format!("DELETE FROM {table} WHERE expires_at <= ?1"),
        &[SqlValue::from(now_str)],
    )?;
    let pending = tx
        .query_one(&format!("SELECT count(*) FROM {table}"), &[])?
        .map(|r| Cells(&r).int(0))
        .unwrap_or(0);
    let overflow = pending - max_rows + 1;
    if overflow > 0 {
        tx.execute(
            &format!(
                "DELETE FROM {table}
                 WHERE {key_col} IN (
                     SELECT {key_col} FROM {table} ORDER BY expires_at ASC LIMIT ?1
                 )"
            ),
            &[SqlValue::from(overflow)],
        )?;
    }
    Ok(())
}

fn insert_token_row(
    tx: &dyn SqlBackend,
    id: &str,
    user_id: Option<&str>,
    label: &str,
    raw_token: &str,
    now_str: &str,
    exp_str: Option<&str>,
) -> Result<AuthTokenRecord, AuthError> {
    let token_hash = hash_secret(raw_token);
    tx.execute(
        "INSERT INTO auth_tokens (id, user_id, label, token_hash, created_at, expires_at, revoked_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL)",
        &[
            SqlValue::from(id),
            text_param(user_id),
            SqlValue::from(label),
            SqlValue::from(token_hash),
            SqlValue::from(now_str),
            text_param(exp_str),
        ],
    )?;
    Ok(AuthTokenRecord {
        id: id.to_owned(),
        user_id: user_id.map(str::to_owned),
        label: label.to_owned(),
        created_at: now_str.to_owned(),
        expires_at: exp_str.map(str::to_owned),
        revoked_at: None,
    })
}

fn unique_user_token_label(
    tx: &dyn SqlBackend,
    user_id: &str,
    base: &str,
) -> Result<String, AuthError> {
    let base: String = base.chars().take(MAX_TOKEN_LABEL_LEN).collect();
    let label_taken = |candidate: &str| -> Result<bool, AuthError> {
        Ok(tx
            .query_one(
                "SELECT 1 FROM auth_tokens WHERE user_id = ?1 AND label = ?2 AND revoked_at IS NULL",
                &[SqlValue::from(user_id), SqlValue::from(candidate)],
            )?
            .is_some())
    };
    if !label_taken(&base)? {
        return Ok(base);
    }
    for n in 2u64.. {
        let suffix = format!("-{n}");
        let prefix_len = MAX_TOKEN_LABEL_LEN.saturating_sub(suffix.len());
        let prefix: String = base.chars().take(prefix_len).collect();
        let trimmed = prefix.trim_end_matches('-');
        let stem = if trimmed.is_empty() {
            prefix.as_str()
        } else {
            trimmed
        };
        let candidate = format!("{stem}{suffix}");
        if !label_taken(&candidate)? {
            return Ok(candidate);
        }
    }
    unreachable!("unbounded integer suffix search")
}

fn auth_token_from_cells(cells: &Cells<'_>) -> AuthTokenRecord {
    AuthTokenRecord {
        id: cells.text(0),
        user_id: cells.opt_text(1),
        label: cells.text(2),
        created_at: cells.text(3),
        expires_at: cells.opt_text(4),
        revoked_at: cells.opt_text(5),
    }
}

struct UpsertUser<'a> {
    existing_id: Option<&'a str>,
    new_id: &'a str,
    login: &'a str,
    email: Option<&'a str>,
    display_name: Option<&'a str>,
    role: Role,
    now_str: &'a str,
}

fn upsert_user(tx: &dyn SqlBackend, user: UpsertUser<'_>) -> Result<String, AuthError> {
    if let Some(id) = user.existing_id {
        tx.execute(
            "UPDATE users
             SET email = coalesce(?2, email),
                 display_name = coalesce(?3, display_name),
                 role = ?4
             WHERE id = ?1",
            &[
                SqlValue::from(id),
                text_param(user.email),
                text_param(user.display_name),
                SqlValue::from(user.role.as_str()),
            ],
        )?;
        Ok(id.to_owned())
    } else {
        tx.execute(
            "INSERT INTO users (id, login, email, display_name, role, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            &[
                SqlValue::from(user.new_id),
                SqlValue::from(user.login),
                text_param(user.email),
                text_param(user.display_name),
                SqlValue::from(user.role.as_str()),
                SqlValue::from(user.now_str),
            ],
        )?;
        Ok(user.new_id.to_owned())
    }
}

fn parse_allowlist_role(raw: &str) -> Result<Role, AuthError> {
    Role::parse(raw).ok_or_else(|| AuthError::BadInput("corrupt allowlist role".into()))
}

fn normalize_login(raw: &str) -> Result<String, AuthError> {
    let login = raw.trim().to_ascii_lowercase();
    if login.is_empty() {
        Err(AuthError::BadInput("login cannot be blank".into()))
    } else {
        Ok(login)
    }
}

fn lookup_allowlist_role(tx: &dyn SqlBackend, login: &str) -> Result<Option<Role>, AuthError> {
    let row = tx.query_one(
        "SELECT role FROM allowlist WHERE lower(login) = lower(?1)",
        &[SqlValue::from(login)],
    )?;
    row.map(|r| parse_allowlist_role(&Cells(&r).text(0)))
        .transpose()
}

fn query_user(
    backend: &dyn SqlBackend,
    where_sql: &str,
    params: &[SqlValue],
) -> Result<Option<UserRecord>, AuthError> {
    let sql = format!("SELECT {USER_COLUMNS} FROM users WHERE {where_sql}");
    let row = backend.query_one(&sql, params)?;
    row.as_ref()
        .map(|r| user_from_cells(&Cells(r), 0))
        .transpose()
}

fn get_user_by_id(backend: &dyn SqlBackend, id: &str) -> Result<Option<UserRecord>, AuthError> {
    query_user(backend, "id = ?1", &[SqlValue::from(id)])
}

fn find_user_by_login(
    backend: &dyn SqlBackend,
    login: &str,
) -> Result<Option<UserRecord>, AuthError> {
    query_user(
        backend,
        "lower(login) = lower(?1)",
        &[SqlValue::from(login)],
    )
}

fn find_user_by_login_or_id(
    backend: &dyn SqlBackend,
    id: &str,
    login: &str,
) -> Result<Option<UserRecord>, AuthError> {
    query_user(
        backend,
        "id = ?1 OR lower(login) = lower(?2) LIMIT 1",
        &[SqlValue::from(id), SqlValue::from(login)],
    )
}

fn user_from_cells(cells: &Cells<'_>, offset: usize) -> Result<UserRecord, AuthError> {
    let role_str = cells.text(offset + 4);
    let role = Role::parse(&role_str)
        .ok_or_else(|| AuthError::BadInput(format!("corrupt user role {role_str:?}")))?;
    Ok(UserRecord {
        id: cells.text(offset),
        login: cells.text(offset + 1),
        email: cells.opt_text(offset + 2),
        display_name: cells.opt_text(offset + 3),
        role,
        created_at: cells.text(offset + 5),
    })
}
