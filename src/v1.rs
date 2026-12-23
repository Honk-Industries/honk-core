//! Read-only access to threads written before journal v2 (`thread.hlog`).
//!
//! They can be inspected and exported (`I-15`). They cannot be continued.

use crate::durability::{hex_encode, verify_blob_readonly};
use crate::frame::{self, Layout, Tail};
use serde_json::{json, Value};
use std::fs;
use std::path::Path;

const FILE: &str = "thread.hlog";
const KINDS: [&str; 7] = [
    "user_message",
    "assistant_message",
    "dispatch_intent",
    "dispatch_receipt",
    "dispatch_error",
    "tool_intent",
    "tool_receipt",
];

fn name(t: &str, _partial: bool) -> bool {
    !t.is_empty()
}
fn kind(t: &str, partial: bool) -> bool {
    KINDS.iter().any(|k| if partial { k.starts_with(t) } else { *k == t })
}
fn blob(t: &str, partial: bool) -> bool {
    t == "-"
        || (t.bytes().all(|b| b.is_ascii_hexdigit())
            && (t.len() == 64 || (partial && t.len() < 64)))
}
fn number(t: &str, _partial: bool) -> bool {
    !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit())
}

/// Metadata: operation id, kind, intent id, blob hash, blob length.
const LAYOUT: Layout = Layout { magic: "HLOG1", meta: &[name, kind, name, blob, number] };

pub fn exists(dir: &Path) -> bool {
    dir.join(FILE).exists()
}

/// Every intact event with its content, and how the log ends.
pub fn read(dir: &Path) -> Result<(Vec<Value>, Tail), String> {
    let raw = fs::read(dir.join(FILE)).map_err(|e| format!("read {FILE}: {e}"))?;
    let (frames, tail) = frame::parse(&LAYOUT, &raw);
    let mut events = Vec::with_capacity(frames.len());
    for f in frames {
        let bytes = if f.meta[3] == "-" {
            f.payload.to_vec()
        } else {
            let len = f.meta[4].parse().map_err(|_| "bad blob length".to_string())?;
            verify_blob_readonly(dir, f.meta[3], len)
                .map_err(|e| format!("refused_dangling_blob (seq={}): {e}", f.seq))?
        };
        // Messages are plain text; every other kind is a JSON object.
        let payload = match String::from_utf8(bytes) {
            Err(e) => json!({"not_utf8_hex": hex_encode(e.as_bytes())}),
            Ok(text) if f.meta[1].ends_with("_message") => Value::String(text),
            Ok(text) => serde_json::from_str(&text).unwrap_or(Value::String(text)),
        };
        events.push(json!({
            "seq": f.seq,
            "op_id": f.meta[0],
            "kind": f.meta[1],
            "intent_id": (f.meta[2] != "-").then_some(f.meta[2]),
            "payload": payload,
        }));
    }
    Ok((events, tail))
}
