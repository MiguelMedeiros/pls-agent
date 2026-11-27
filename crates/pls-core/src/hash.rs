//! Byte-for-byte port of `hashFromJSON` from pls-core (TypeScript).
//!
//! The TypeScript code runs `sortObjectProperties` on the object and then
//! `JSON.stringify`. Three JavaScript details change the bytes, and this module
//! copies all of them:
//!
//! - `typeof [] == "object"`, so arrays become objects keyed `"0"`, `"1"`, ...
//! - Keys are sorted with the default `Array.prototype.sort`, which compares
//!   UTF-16 code units.
//! - When the sorted object is printed, JavaScript puts integer-like keys first,
//!   in numeric order, then the other keys in insertion (sorted) order.
//!
//! `typeof null == "object"` too, and `Object.keys(null)` throws, so a `null`
//! anywhere makes the web app fail. This module returns an error for it.

use anyhow::{bail, Result};
use bitcoin::hashes::{sha256, Hash};
use serde_json::Value;

/// SHA-256 of the canonical JSON, as the web app computes it.
pub fn hash_from_json(value: &Value) -> Result<[u8; 32]> {
    let json = canonical_json(value)?;
    Ok(sha256::Hash::hash(json.as_bytes()).to_byte_array())
}

/// SHA-256 of raw bytes (the contract document file).
pub fn hash_bytes(bytes: &[u8]) -> [u8; 32] {
    sha256::Hash::hash(bytes).to_byte_array()
}

/// The exact string the web app hashes.
pub fn canonical_json(value: &Value) -> Result<String> {
    match value {
        Value::Object(_) => {
            let mut out = String::new();
            write_value(value, &mut out)?;
            Ok(out)
        }
        _ => bail!("hashFromJSON expects a JSON object at the top level"),
    }
}

fn write_value(value: &Value, out: &mut String) -> Result<()> {
    match value {
        Value::Null => bail!("null is not allowed: the web app throws on it"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => out.push_str(&js_number(n)?),
        Value::String(s) => out.push_str(&serde_json::to_string(s)?),
        Value::Array(items) => {
            let entries: Vec<(String, &Value)> = items
                .iter()
                .enumerate()
                .map(|(i, v)| (i.to_string(), v))
                .collect();
            write_object(entries, out)?;
        }
        Value::Object(map) => {
            let entries: Vec<(String, &Value)> =
                map.iter().map(|(k, v)| (k.clone(), v)).collect();
            write_object(entries, out)?;
        }
    }
    Ok(())
}

fn write_object(mut entries: Vec<(String, &Value)>, out: &mut String) -> Result<()> {
    // Integer-like keys first, numeric order; the rest by UTF-16 code units.
    entries.sort_by(|(a, _), (b, _)| match (array_index(a), array_index(b)) {
        (Some(x), Some(y)) => x.cmp(&y),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => a.encode_utf16().cmp(b.encode_utf16()),
    });

    out.push('{');
    for (i, (key, value)) in entries.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&serde_json::to_string(key)?);
        out.push(':');
        write_value(value, out)?;
    }
    out.push('}');
    Ok(())
}

/// A key JavaScript treats as an array index: a canonical decimal below 2^32 - 1.
fn array_index(key: &str) -> Option<u64> {
    if key.is_empty() || !key.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if key.len() > 1 && key.starts_with('0') {
        return None;
    }
    key.parse::<u64>().ok().filter(|n| *n < 4_294_967_295)
}

fn js_number(n: &serde_json::Number) -> Result<String> {
    if let Some(i) = n.as_i64() {
        return Ok(i.to_string());
    }
    if let Some(u) = n.as_u64() {
        return Ok(u.to_string());
    }
    match n.as_f64() {
        Some(f) if f.is_finite() && f.fract() == 0.0 && f.abs() < 1e21 => Ok(format!("{f:.0}")),
        _ => bail!("only integer numbers are supported in contracts, got {n}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn arrays_become_objects() {
        let v = json!({"b": ["x", "y"], "a": 1});
        assert_eq!(
            canonical_json(&v).unwrap(),
            r#"{"a":1,"b":{"0":"x","1":"y"}}"#
        );
    }

    #[test]
    fn integer_keys_come_first_in_numeric_order() {
        let items: Vec<String> = (0..12).map(|i| i.to_string()).collect();
        let v = json!({ "z": items, "10": true, "a": false });
        assert_eq!(
            canonical_json(&v).unwrap(),
            r#"{"10":true,"a":false,"z":{"0":"0","1":"1","2":"2","3":"3","4":"4","5":"5","6":"6","7":"7","8":"8","9":"9","10":"10","11":"11"}}"#
        );
    }

    #[test]
    fn null_is_rejected() {
        assert!(canonical_json(&json!({"a": null})).is_err());
    }
}
