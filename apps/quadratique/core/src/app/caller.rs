use std::sync::LazyLock;

use acid_cat_core::remote::Refusal;
use http::HeaderMap;
use serde_json::{Value, json};

use crate::domain::{Actor, Caller, WorkingCopy};

pub const ACTOR_HEADER: &str = "quadratique-actor";
pub const REPOSITORY_HEADER: &str = "quadratique-repository";
pub const REMOTE_HEADER: &str = "quadratique-remote";
pub const WORKTREE_HEADER: &str = "quadratique-worktree";
pub const BRANCH_HEADER: &str = "quadratique-branch";
pub const HEAD_HEADER: &str = "quadratique-head";
pub const MACHINE_HEADER: &str = "quadratique-machine";

const MAX_MACHINE_LEN: usize = 128;

static ACTOR_SCHEMA: LazyLock<jsonschema::Validator> = LazyLock::new(|| {
    let schema = json!({ "$ref": "#/$defs/Actor", "$defs": super::catalog::types() });
    jsonschema::validator_for(&schema).expect("the catalog's Actor is a JSON Schema")
});

pub fn caller_of(headers: &HeaderMap) -> Result<Caller, Refusal> {
    let actor = match header(headers, ACTOR_HEADER)? {
        None => Actor::without_header(),
        Some(record) => actor_of(&record)?,
    };
    let machine = header(headers, MACHINE_HEADER)?
        .filter(|value| value.chars().count() <= MAX_MACHINE_LEN && !value.trim().is_empty());
    let remote = match header(headers, REMOTE_HEADER)? {
        None => None,
        Some(raw) => Some(crate::git::remote::normalize_remote(&raw).ok_or_else(|| {
            Refusal::new(
                400,
                format!("The header {REMOTE_HEADER} is not a valid Git remote URL."),
            )
        })?),
    };
    let head = header(headers, HEAD_HEADER)?
        .map(|raw| parse_head(&raw))
        .transpose()?;
    Ok(Caller {
        actor,
        working_copy: WorkingCopy {
            repository: header(headers, REPOSITORY_HEADER)?,
            remote,
            worktree: header(headers, WORKTREE_HEADER)?,
            branch: header(headers, BRANCH_HEADER)?,
            head,
            machine,
            contains: None,
        },
    })
}

pub fn encode_header(text: &str) -> String {
    let mut encoded = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_graphic() && byte != b'%' {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

pub fn decode_header(encoded: &[u8]) -> Option<String> {
    let mut bytes = Vec::with_capacity(encoded.len());
    let mut rest = encoded;
    while let Some((&byte, after)) = rest.split_first() {
        if byte == b'%' {
            let hex = std::str::from_utf8(after.get(..2)?).ok()?;
            bytes.push(u8::from_str_radix(hex, 16).ok()?);
            rest = &after[2..];
        } else {
            bytes.push(byte);
            rest = after;
        }
    }
    String::from_utf8(bytes).ok()
}

fn header(headers: &HeaderMap, name: &str) -> Result<Option<String>, Refusal> {
    let Some(value) = headers.get(name) else {
        return Ok(None);
    };
    let text = decode_header(value.as_bytes()).ok_or_else(|| {
        Refusal::new(
            400,
            format!("The header {name} is not percent-encoded UTF-8."),
        )
    })?;
    Ok(Some(text).filter(|text| !text.is_empty()))
}

fn parse_head(raw: &str) -> Result<String, Refusal> {
    if (raw.len() == 40 || raw.len() == 64) && raw.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(raw.to_ascii_lowercase())
    } else {
        Err(Refusal::new(
            400,
            format!("The header {HEAD_HEADER} is not a valid Git commit SHA."),
        ))
    }
}

fn actor_of(record: &str) -> Result<Actor, Refusal> {
    let invalid = |problem: &str| {
        Refusal::new(
            400,
            format!("The header {ACTOR_HEADER} is not an actor record: {problem}."),
        )
    };
    let value: Value = serde_json::from_str(record).map_err(|_| invalid("not JSON"))?;
    if !ACTOR_SCHEMA.is_valid(&value) {
        return Err(invalid("it does not agree with the catalog's Actor"));
    }
    serde_json::from_value(value)
        .map(|actor: Actor| actor.without_blank_ids().with_principal(None))
        .map_err(|error| invalid(&error.to_string()))
}

#[cfg(test)]
mod tests {
    use http::{HeaderMap, HeaderValue};

    use super::*;

    #[test]
    fn parses_valid_head_shas_and_rejects_malformed_values() {
        let mut headers = HeaderMap::new();
        let sha1 = "A1B2C3D4E5F60718293A4B5C6D7E8F9012345678";
        headers.insert(HEAD_HEADER, HeaderValue::from_static(sha1));
        let caller = caller_of(&headers).expect("valid sha1");
        assert_eq!(
            caller.working_copy.head.as_deref(),
            Some("a1b2c3d4e5f60718293a4b5c6d7e8f9012345678")
        );

        let sha256 = "0".repeat(64);
        headers.insert(HEAD_HEADER, HeaderValue::from_str(&sha256).unwrap());
        let caller = caller_of(&headers).expect("valid sha256");
        assert_eq!(caller.working_copy.head.as_deref(), Some(sha256.as_str()));

        for bad in ["main", "abc", &"z".repeat(40), &"0".repeat(41)] {
            headers.insert(HEAD_HEADER, HeaderValue::from_str(bad).unwrap());
            let err = caller_of(&headers).expect_err(bad);
            assert_eq!(err.status, 400);
        }
    }
}
