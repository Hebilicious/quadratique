use std::collections::BTreeSet;

use super::backend::{Cells, SqlBackend};
use super::error::StoreError;

const MASK28: u32 = 0x0FFF_FFFF;
const A1: u32 = 0x09E3_779B;
const A2: u32 = 0x0517_CC1B;
const K1: u32 = 0x0A5A_55AA;
const K2: u32 = 0x03C6_EF37;

const fn mod_inv28(a: u32) -> u32 {
    let mut x = 1u32;
    x = x.wrapping_mul(2u32.wrapping_sub(a.wrapping_mul(x)));
    x = x.wrapping_mul(2u32.wrapping_sub(a.wrapping_mul(x)));
    x = x.wrapping_mul(2u32.wrapping_sub(a.wrapping_mul(x)));
    x = x.wrapping_mul(2u32.wrapping_sub(a.wrapping_mul(x)));
    x = x.wrapping_mul(2u32.wrapping_sub(a.wrapping_mul(x)));
    x & MASK28
}

const A1_INV: u32 = mod_inv28(A1);
const A2_INV: u32 = mod_inv28(A2);

const _: () = assert!((A1.wrapping_mul(A1_INV)) & MASK28 == 1);
const _: () = assert!((A2.wrapping_mul(A2_INV)) & MASK28 == 1);

pub(crate) const fn permute28(seq: u32) -> u32 {
    let x = (seq & MASK28).wrapping_add(K1).wrapping_mul(A1) & MASK28;
    let x = (x ^ (x >> 14)) ^ K2;
    let x = ((x & 0x3FFF) << 14) | (x >> 14);
    let x = x.wrapping_mul(A2) & MASK28;
    (x ^ (x >> 14)) & MASK28
}

pub(crate) const fn unpermute28(tag: u32) -> u32 {
    let x = tag & MASK28;
    let x = x ^ (x >> 14);
    let x = x.wrapping_mul(A2_INV) & MASK28;
    let x = ((x & 0x3FFF) << 14) | (x >> 14);
    let x = x ^ K2;
    let x = x ^ (x >> 14);
    x.wrapping_mul(A1_INV).wrapping_sub(K1) & MASK28
}

pub(crate) fn generate(seq: i64) -> Result<String, StoreError> {
    let tag = permute28(u32_seq(seq)?);
    let mut nonce = [0u8; 5];
    getrandom::fill(&mut nonce).map_err(|error| StoreError::Engine(error.to_string()))?;
    let mut id = format!("{tag:07x}");
    for byte in &nonce[..4] {
        id.push_str(&format!("{byte:02x}"));
    }
    id.push_str(&format!("{:x}", nonce[4] >> 4));
    Ok(id)
}

fn u32_seq(seq: i64) -> Result<u32, StoreError> {
    let raw = u32::try_from(seq)
        .map_err(|_| StoreError::Engine(format!("commit seq {seq} out of 28-bit range")))?;
    if raw > MASK28 {
        return Err(StoreError::Engine(format!(
            "commit seq {seq} exceeds 28-bit space"
        )));
    }
    Ok(raw)
}

pub(crate) fn is_native_for_seq(commit_id: &str, seq: i64) -> bool {
    let Ok(raw) = u32_seq(seq) else {
        return false;
    };
    commit_id.len() == 16
        && is_lower_hex(commit_id)
        && u32::from_str_radix(&commit_id[..7], 16) == Ok(permute28(raw))
}

fn is_lower_hex(text: &str) -> bool {
    text.bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(crate) fn is_valid_commit_prefix(prefix: &str) -> bool {
    (7..=64).contains(&prefix.len()) && is_lower_hex(prefix)
}

fn next_ascii_prefix(prefix: &str) -> Option<String> {
    let mut bytes = prefix.as_bytes().to_vec();
    let last = bytes.last_mut()?;
    if *last >= 0x7f {
        return None;
    }
    *last += 1;
    Some(String::from_utf8(bytes).expect("ascii prefix"))
}

pub(crate) fn resolve_prefix(
    backend: &dyn SqlBackend,
    prefix: &str,
) -> Result<Option<(i64, String)>, StoreError> {
    if !is_valid_commit_prefix(prefix) {
        return Ok(None);
    }
    let mut matches: BTreeSet<(i64, String)> = BTreeSet::new();

    if let Ok(tag) = u32::from_str_radix(&prefix[..7], 16) {
        let candidate_seq = i64::from(unpermute28(tag));
        if candidate_seq > 0
            && let Some(row) = backend.query_one(
                "SELECT seq, commit_id FROM events WHERE seq = ?",
                &[candidate_seq.into()],
            )?
        {
            let cells = Cells(&row);
            let seq = cells.int(0);
            let commit_id = cells.text(1);
            if commit_id.starts_with(prefix) {
                matches.insert((seq, commit_id));
            }
        }
    }

    let imported = match next_ascii_prefix(prefix) {
        Some(upper) => backend.query(
            "SELECT seq, commit_id FROM imported_commits \
             WHERE commit_id >= ? AND commit_id < ? LIMIT 2",
            &[prefix.into(), upper.into()],
        )?,
        None => backend.query(
            "SELECT seq, commit_id FROM imported_commits WHERE commit_id >= ? LIMIT 2",
            &[prefix.into()],
        )?,
    };
    for row in imported {
        let cells = Cells(&row);
        matches.insert((cells.int(0), cells.text(1)));
    }

    if matches.len() == 1 {
        Ok(matches.into_iter().next())
    } else {
        Ok(None)
    }
}
