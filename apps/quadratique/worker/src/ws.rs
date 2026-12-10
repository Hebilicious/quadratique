use std::sync::Arc;

use jiff::Timestamp;
use quadratique_core::auth::store::RevocationEffect;
use quadratique_core::domain::Caller;
use quadratique_core::hosted::RevocationSink;
use serde::{Deserialize, Serialize};

pub const MAX_WS_ATTACHMENT_BYTES: usize = 2_048;
pub const MAX_SUBSCRIPTIONS_PER_WS: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WsSubscription {
    pub id: String,
    pub event: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issue: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_age_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub after_gap: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WsAttachment {
    #[serde(rename = "i")]
    pub initialized: bool,
    #[serde(rename = "t")]
    pub target: String,
    #[serde(rename = "l", default, skip_serializing_if = "Option::is_none")]
    pub login: Option<String>,
    pub caller: Caller,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_exp: Option<i64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub filter: Vec<WsSubscription>,
}

impl WsAttachment {
    pub fn to_compact_json(&self) -> Result<String, String> {
        let json = serde_json::to_string(self).map_err(|e| e.to_string())?;
        if json.len() > MAX_WS_ATTACHMENT_BYTES {
            return Err(format!(
                "WebSocket attachment is {} bytes, exceeding the {MAX_WS_ATTACHMENT_BYTES}-byte limit",
                json.len()
            ));
        }
        Ok(json)
    }

    pub fn from_compact_json(raw: &str) -> Result<Self, String> {
        serde_json::from_str(raw).map_err(|e| e.to_string())
    }

    pub fn is_expired_at(&self, now: Timestamp) -> bool {
        self.auth_exp.is_some_and(|exp| now.as_second() >= exp)
    }
}

pub trait WsSocket: Send + Sync {
    fn as_any(&self) -> &dyn std::any::Any;
    fn send_text(&self, text: &str) -> Result<(), String>;
    fn close(&self, code: u16, reason: &str) -> Result<(), String>;
    fn raw_attachment(&self) -> Result<Option<String>, String>;
    fn set_raw_attachment(&self, raw: &str) -> Result<(), String>;

    fn get_attachment(&self) -> Result<Option<WsAttachment>, String> {
        self.raw_attachment()?
            .map(|raw| WsAttachment::from_compact_json(&raw))
            .transpose()
    }

    fn set_attachment(&self, attachment: &WsAttachment) -> Result<(), String> {
        let encoded = attachment.to_compact_json()?;
        self.set_raw_attachment(&encoded)
    }
}

pub trait DoHost: Send + Sync {
    fn accept_websocket(
        &self,
        socket: Box<dyn WsSocket>,
        tags: &[&str],
        raw_attachment: &str,
    ) -> Result<(), String>;
    fn get_websockets(&self) -> Vec<Box<dyn WsSocket>>;
    fn get_websockets_with_tag(&self, tag: &str) -> Vec<Box<dyn WsSocket>>;
}

pub struct DoRevocationSink {
    host: Arc<dyn DoHost>,
}

impl DoRevocationSink {
    pub fn new(host: Arc<dyn DoHost>) -> Self {
        Self { host }
    }
}

impl RevocationSink for DoRevocationSink {
    fn revoke(&self, effect: &RevocationEffect) {
        for tag in effect.tags() {
            for ws in self.host.get_websockets_with_tag(&tag) {
                let _ = ws.close(
                    acid_cat_core::http::ws::close_codes::UNAUTHORIZED,
                    "revoked",
                );
            }
        }
    }
}
