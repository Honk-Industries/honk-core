//! Equivalent logical event model, recovery/inspection classification, and oracle
//! comparison structures shared identically by Candidate 1 and Candidate 4 (B1 & B2).

use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventKind {
    UserTurn,
    AssistantTurn,
    Intent,
    Receipt,
}

impl EventKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::UserTurn => "user_turn",
            Self::AssistantTurn => "assistant_turn",
            Self::Intent => "intent",
            Self::Receipt => "receipt",
        }
    }

    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "user_turn" => Ok(Self::UserTurn),
            "assistant_turn" => Ok(Self::AssistantTurn),
            "intent" => Ok(Self::Intent),
            "receipt" => Ok(Self::Receipt),
            other => Err(format!("unknown event kind: {other}")),
        }
    }
}

/// Input specification for appending one logical event.
#[derive(Debug, Clone)]
pub struct EventInput {
    pub op_id: String,
    pub kind: EventKind,
    pub intent_id: Option<String>,
    /// Inline payload bytes (empty if external blob is used, or small inline content).
    pub payload_inline: Vec<u8>,
    /// Optional external content-addressed blob payload (published via ADR-0007 #5 order).
    pub external_blob: Option<Vec<u8>>,
}

/// Recovered logical event used for cross-candidate oracle equality verification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogicalEvent {
    pub seq: u64,
    pub op_id: String,
    pub kind: EventKind,
    pub intent_id: Option<String>,
    pub payload_inline_sha256: String,
    pub payload_inline_len: u64,
    pub blob_sha256: Option<String>,
    pub blob_len: Option<u64>,
}

/// Result of appending one logical event, including application-level write metrics.
#[derive(Debug, Clone)]
pub struct CommitResult {
    pub seq: u64,
    pub app_bytes_written: u64,
    pub logical_payload_bytes: u64,
    pub blob_sha256: Option<String>,
}

/// Side-effect-free inspection outcome (B2: never mutates protected source).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InspectOutcome {
    Clean {
        events: Vec<LogicalEvent>,
        unresolved_intents: Vec<String>,
    },
    RefusedTruncatedTail {
        valid_prefix_count: usize,
        truncated_offset: u64,
        detail: String,
    },
    RefusedHotJournal {
        detail: String,
    },
    RefusedCorruption {
        detail: String,
    },
    RefusedDanglingBlob {
        seq: u64,
        sha256: String,
        detail: String,
    },
}

/// Explicit writer recovery outcome (separate from read-only inspection).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecoveryOutcome {
    Clean {
        events: Vec<LogicalEvent>,
        unresolved_intents: Vec<String>,
    },
    RepairedTrailingTruncate {
        events: Vec<LogicalEvent>,
        unresolved_intents: Vec<String>,
        truncated_bytes: u64,
    },
    RolledBackHotJournal {
        events: Vec<LogicalEvent>,
        unresolved_intents: Vec<String>,
    },
    RefusedInteriorCorruption {
        detail: String,
    },
    RefusedDanglingBlob {
        detail: String,
    },
}

/// Classify all durable `Intent` records that lack a matching durable `Receipt`
/// as `uncertain_external_effect` (ADR-0007 #2 — zero automatic retry).
pub fn classify_unresolved_intents(events: &[LogicalEvent]) -> Vec<String> {
    let mut intents: Vec<String> = Vec::new();
    let mut settled: BTreeSet<String> = BTreeSet::new();
    for ev in events {
        match ev.kind {
            EventKind::Intent => {
                if let Some(ref iid) = ev.intent_id {
                    intents.push(iid.clone());
                }
            }
            EventKind::Receipt => {
                if let Some(ref iid) = ev.intent_id {
                    settled.insert(iid.clone());
                }
            }
            _ => {}
        }
    }
    intents
        .into_iter()
        .filter(|id| !settled.contains(id))
        .collect()
}

/// Minimal deterministic JSON string escaping helper (zero serde proc-macro overhead).
pub fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
