//! B3 6-step execution engine: authority validation, cross-file durable intent -> atomic cap
//! reservation -> single sync HTTP dispatch -> durable receipt -> idempotent ledger settlement.
//!
//! Guarantees:
//! - Blank single-shot (`--no-store`, no budget): `1 invoke = 1 HTTP request`, zero storage I/O.
//! - `--no-store` with a configured strict budget cap STILL enforces atomic ledger reservations!
//! - Restoring an older thread backup never grants renewed spend authority or duplicates settled ops.
//! - Any crash between durable reservation and verified receipt retains reservation liability and
//!   refuses automatic retry (`uncertain_external_effect`).

use crate::config::HonkConfig;
use crate::durability::{sha256_hex, trigger_sigkill};
use crate::http_client::{build_wire_request, dispatch_once, ChatMessage};
use crate::ledger::{self, OpLedgerState, SettleResult};
use crate::money::{compute_candidate_max_picos, BillingOutcome, PicoUsd};
use crate::store::{
    self, DispatchIntentPayload, DispatchReceiptPayload, ThreadEventKind, ThreadInspectOutcome,
    ThreadWriter,
};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Narrow test-only crash-injection points covering EVERY pair of B3 steps (1->2..5->6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrashStep {
    None,
    AfterIntentBeforeReserve,
    AfterReserveBeforeDispatch,
    AfterDispatchBeforeReceipt,
    AfterReceiptBeforeSettle,
}

impl CrashStep {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "none" => Ok(Self::None),
            "after_intent_before_reserve" => Ok(Self::AfterIntentBeforeReserve),
            "after_reserve_before_dispatch" => Ok(Self::AfterReserveBeforeDispatch),
            "after_dispatch_before_receipt" => Ok(Self::AfterDispatchBeforeReceipt),
            "after_receipt_before_settle" => Ok(Self::AfterReceiptBeforeSettle),
            other => Err(format!("unknown crash step: {other}")),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunOutcome {
    pub op_id: String,
    pub assistant_text: String,
    pub http_status: u16,
    pub response_provider: Option<String>,
    pub response_model: Option<String>,
    pub prompt_tokens: Option<u64>,
    pub cached_tokens: Option<u64>,
    pub completion_tokens: Option<u64>,
    pub reasoning_tokens: Option<u64>,
    pub candidate_max_picos: PicoUsd,
    pub billing: BillingOutcome,
    pub wire_request_bytes: usize,
    pub wire_request_sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReconcileReport {
    pub settled_from_receipts: Vec<String>,
    pub already_settled_idempotent: Vec<String>,
    pub uncertain_intents_without_receipt: Vec<String>,
}

/// Build deterministic message array from optional static system prompt + committed thread
/// history + current user prompt. Identical inputs always serialize byte-for-byte identically.
pub fn assemble_messages(
    system_prompt: Option<&str>,
    thread_events: &[store::StoredThreadEvent],
    user_prompt: &str,
) -> Vec<ChatMessage> {
    let mut msgs = Vec::new();
    if let Some(sp) = system_prompt {
        if !sp.is_empty() {
            msgs.push(ChatMessage {
                role: "system".to_string(),
                content: sp.to_string(),
            });
        }
    }
    for ev in thread_events {
        match ev.kind {
            ThreadEventKind::UserMessage => {
                msgs.push(ChatMessage {
                    role: "user".to_string(),
                    content: String::from_utf8_lossy(&ev.payload_bytes).into_owned(),
                });
            }
            ThreadEventKind::AssistantMessage => {
                msgs.push(ChatMessage {
                    role: "assistant".to_string(),
                    content: String::from_utf8_lossy(&ev.payload_bytes).into_owned(),
                });
            }
            ThreadEventKind::DispatchIntent | ThreadEventKind::DispatchReceipt => {}
        }
    }
    msgs.push(ChatMessage {
        role: "user".to_string(),
        content: user_prompt.to_string(),
    });
    msgs
}

/// Conservative upper bound on prompt tokens (1 token per UTF-8 byte + 64 framing slack,
/// safe against worst-case byte-level BPE single-byte tokenization).
fn conservative_prompt_tokens_upper(messages: &[ChatMessage]) -> u64 {
    let total_bytes: usize = messages
        .iter()
        .map(|m| m.role.len() + m.content.len() + 16)
        .sum();
    (total_bytes as u64).saturating_add(64)
}

/// Execute one single-shot or multi-turn inference under the exact B3 6-step protocol.
pub fn execute_run(
    cfg: &HonkConfig,
    op_id: &str,
    user_prompt: &str,
    thread_dir: Option<&Path>,
    crash_step: CrashStep,
) -> Result<RunOutcome, String> {
    // STEP 1: Validate current dispatch authority, credentials, route & pricing bounds; acquire thread ownership.
    if !cfg.authority.allow_dispatch {
        return Err(
            "authority_revoked: cfg.authority.allow_dispatch=false blocks dispatch".to_string(),
        );
    }
    cfg.validate()?;

    let api_key: Option<String> = match cfg.route.api_key_env {
        Some(ref env_name) => {
            let val = std::env::var(env_name).map_err(|_| {
                format!("missing required API key env var {env_name:?} (zero ambient fallback)")
            })?;
            if val.trim().is_empty() {
                return Err(format!("API key env var {env_name:?} is empty"));
            }
            Some(val)
        }
        None => None,
    };

    let mut thread_writer: Option<ThreadWriter> = match thread_dir {
        Some(td) => {
            let w = ThreadWriter::open(td)?;
            let unresolved = w.unresolved_intents();
            if !unresolved.is_empty() {
                return Err(format!(
                    "uncertain_external_effect: thread has unresolved intent(s) {unresolved:?}; refusing automatic retry or continuation until reconciled"
                ));
            }
            Some(w)
        }
        None => None,
    };

    let history = thread_writer.as_ref().map(|w| w.events()).unwrap_or(&[]);
    let messages = assemble_messages(cfg.system_prompt.as_deref(), history, user_prompt);
    let wire = build_wire_request(&cfg.route, &messages)?;
    let req_sha = sha256_hex(&wire.body_bytes);

    // Compute conservative upper-bound reservation (`PicoUsd`) whenever budget cap is active.
    let cap_opt = cfg.validated_cap_picos()?;
    let candidate_max_picos = if let Some(_cap) = cap_opt {
        if cfg.route.verified_free_or_local {
            PicoUsd::ZERO
        } else {
            let pb = cfg
                .validated_pricing_bound()?
                .ok_or_else(|| "missing pricing_bound under strict cap".to_string())?;
            let pt_upper = conservative_prompt_tokens_upper(&messages);
            if pt_upper > pb.max_prompt_tokens {
                return Err(format!(
                    "prompt_tokens_upper {pt_upper} exceeds pricing_bound.max_prompt_tokens {}",
                    pb.max_prompt_tokens
                ));
            }
            let mt = cfg
                .route
                .max_tokens
                .ok_or_else(|| "missing max_tokens under strict cap".to_string())?;
            compute_candidate_max_picos(
                pt_upper,
                mt,
                pb.input_picos_per_1m,
                pb.output_picos_per_1m,
                pb.per_request_picos,
                pb.safety_buffer_bps,
            )?
        }
    } else {
        PicoUsd::ZERO
    };

    // Sanity ceiling for response usage.cost (10x candidate_max if capped, else $1000) to catch
    // malformed absurd provider billing payloads (`B5`).
    let max_sane_picos = if !candidate_max_picos.is_zero() {
        PicoUsd::from_picos(candidate_max_picos.as_picos().saturating_mul(10)).ok()
    } else {
        PicoUsd::parse_decimal_str("1000.00", false).ok()
    };

    // STEP 2: Durably append prepared DispatchIntent to authoritative thread store (if thread enabled).
    if let Some(ref mut w) = thread_writer {
        let intent_payload = DispatchIntentPayload {
            op_id: op_id.to_string(),
            model: cfg.route.model.clone(),
            base_url: cfg.route.base_url.clone(),
            candidate_max_picos,
            request_sha256: req_sha.clone(),
            user_prompt: user_prompt.to_string(),
        };
        let bytes = serde_json::to_vec(&intent_payload)
            .map_err(|e| format!("serialize DispatchIntent: {e}"))?;
        let intent_frame_op = format!("{op_id}:intent");
        w.append(
            &intent_frame_op,
            ThreadEventKind::DispatchIntent,
            Some(op_id),
            &bytes,
        )?;
        if crash_step == CrashStep::AfterIntentBeforeReserve {
            trigger_sigkill();
        }
    }

    // STEP 3: Atomically reserve against workspace budget ledger (ALWAYS enforced when budget configured, even with --no-store!).
    let ledger_dir_opt = cfg
        .budget
        .as_ref()
        .map(|b| Path::new(b.ledger_dir.as_str()));
    if let (Some(ld), Some(cap)) = (ledger_dir_opt, cap_opt) {
        let thread_ref = thread_dir
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| "stateless_no_store".to_string());
        if let Err(reserve_err) =
            ledger::reserve_atomic(ld, op_id, &thread_ref, candidate_max_picos, cap)
        {
            // Reservation failed BEFORE dispatch — record clean non-dispatched receipt so thread
            // does not look like an uncertain external effect!
            if let Some(ref mut w) = thread_writer {
                let aborted = DispatchReceiptPayload {
                    op_id: op_id.to_string(),
                    http_status: None,
                    response_provider: None,
                    response_model: None,
                    prompt_tokens: None,
                    cached_tokens: None,
                    completion_tokens: None,
                    reasoning_tokens: None,
                    billing: BillingOutcome::VerifiedZero {
                        reason: "aborted_before_dispatch_cap_rejected".to_string(),
                    },
                    assistant_text: None,
                    error_detail: Some(reserve_err.clone()),
                };
                if let Ok(b) = serde_json::to_vec(&aborted) {
                    let _ = w.append(
                        &format!("{op_id}:receipt"),
                        ThreadEventKind::DispatchReceipt,
                        Some(op_id),
                        &b,
                    );
                }
            }
            return Err(reserve_err);
        }
        if crash_step == CrashStep::AfterReserveBeforeDispatch {
            trigger_sigkill();
        }
    }

    // STEP 4: Single synchronous HTTP dispatch (`1 invoke = 1 HTTP request`, zero auto-retry).
    let http_res = dispatch_once(&cfg.route, api_key.as_deref(), &wire, max_sane_picos);
    if crash_step == CrashStep::AfterDispatchBeforeReceipt {
        trigger_sigkill();
    }

    match http_res {
        Err(transport_err) => {
            // Transport failure after dispatch -> uncertain external effect; retain full reservation!
            if let Some(ld) = ledger_dir_opt {
                let _ = ledger::mark_unsettled(ld, op_id, &transport_err);
            }
            Err(transport_err)
        }
        Ok(resp) => {
            // Verify pinned response provider if configured
            let mut provider_escape_err: Option<String> = None;
            if (200..300).contains(&resp.http_status) {
                if let Some(ref exp) = cfg.route.expected_response_provider {
                    let ok = resp
                        .response_provider
                        .as_deref()
                        .map(|rp| rp.eq_ignore_ascii_case(exp))
                        .unwrap_or(false);
                    if !ok {
                        provider_escape_err = Some(format!(
                            "provider_escape: expected {:?}, got {:?}",
                            exp, resp.response_provider
                        ));
                    }
                }
            }

            let is_2xx = (200..300).contains(&resp.http_status);
            let final_error = provider_escape_err
                .clone()
                .or_else(|| resp.raw_error.clone());

            // STEP 5: Durably append verified DispatchReceipt (plus conversation turns on clean 2xx) BEFORE ledger settle.
            if let Some(ref mut w) = thread_writer {
                let receipt_payload = DispatchReceiptPayload {
                    op_id: op_id.to_string(),
                    http_status: Some(resp.http_status),
                    response_provider: resp.response_provider.clone(),
                    response_model: resp.response_model.clone(),
                    prompt_tokens: resp.prompt_tokens,
                    cached_tokens: resp.cached_tokens,
                    completion_tokens: resp.completion_tokens,
                    reasoning_tokens: resp.reasoning_tokens,
                    billing: resp.billing.clone(),
                    assistant_text: if is_2xx {
                        Some(resp.assistant_text.clone())
                    } else {
                        None
                    },
                    error_detail: final_error.clone(),
                };
                let bytes = serde_json::to_vec(&receipt_payload)
                    .map_err(|e| format!("serialize DispatchReceipt: {e}"))?;
                w.append(
                    &format!("{op_id}:receipt"),
                    ThreadEventKind::DispatchReceipt,
                    Some(op_id),
                    &bytes,
                )?;
                if is_2xx && provider_escape_err.is_none() {
                    w.append(
                        &format!("{op_id}:user"),
                        ThreadEventKind::UserMessage,
                        None,
                        user_prompt.as_bytes(),
                    )?;
                    w.append(
                        &format!("{op_id}:assistant"),
                        ThreadEventKind::AssistantMessage,
                        None,
                        resp.assistant_text.as_bytes(),
                    )?;
                }
                if crash_step == CrashStep::AfterReceiptBeforeSettle {
                    trigger_sigkill();
                }
            }

            // STEP 6: Idempotently settle workspace budget ledger (releasing ONLY verified surplus).
            if let Some(ld) = ledger_dir_opt {
                if is_2xx {
                    ledger::settle_idempotent(ld, op_id, &resp.billing)?;
                } else {
                    let reason = format!(
                        "http_status_{}:{}",
                        resp.http_status,
                        final_error.as_deref().unwrap_or("")
                    );
                    ledger::mark_unsettled(ld, op_id, &reason)?;
                }
            }

            if let Some(esc) = provider_escape_err {
                return Err(esc);
            }
            if !is_2xx {
                return Err(format!(
                    "upstream HTTP {}: {}",
                    resp.http_status,
                    final_error.unwrap_or_default()
                ));
            }

            Ok(RunOutcome {
                op_id: op_id.to_string(),
                assistant_text: resp.assistant_text,
                http_status: resp.http_status,
                response_provider: resp.response_provider,
                response_model: resp.response_model,
                prompt_tokens: resp.prompt_tokens,
                cached_tokens: resp.cached_tokens,
                completion_tokens: resp.completion_tokens,
                reasoning_tokens: resp.reasoning_tokens,
                candidate_max_picos,
                billing: resp.billing,
                wire_request_bytes: wire.body_bytes.len(),
                wire_request_sha256: req_sha,
            })
        }
    }
}

/// Idempotently reconcile durable thread receipts into the workspace budget ledger without redispatch (B3).
pub fn reconcile_thread_to_ledger(
    cfg: &HonkConfig,
    thread_dir: &Path,
) -> Result<ReconcileReport, String> {
    if !cfg.authority.allow_reconcile {
        return Err(
            "authority_revoked: cfg.authority.allow_reconcile=false blocks reconciliation"
                .to_string(),
        );
    }
    let ledger_dir = cfg
        .budget
        .as_ref()
        .map(|b| Path::new(b.ledger_dir.as_str()))
        .ok_or_else(|| "no budget.ledger_dir configured".to_string())?;

    let (events, unresolved) = match store::inspect_readonly(thread_dir) {
        ThreadInspectOutcome::Clean {
            events,
            unresolved_intents,
        } => (events, unresolved_intents),
        other => {
            return Err(format!(
                "cannot reconcile non-clean thread (run `honk recover` first): {other:?}"
            ));
        }
    };

    let ledger_summary = ledger::inspect_readonly(ledger_dir)?;
    let mut settled_now = Vec::new();
    let mut already_settled = Vec::new();

    for ev in &events {
        if ev.kind != ThreadEventKind::DispatchReceipt {
            continue;
        }
        let receipt: DispatchReceiptPayload = serde_json::from_slice(&ev.payload_bytes)
            .map_err(|e| format!("decode DispatchReceipt seq {}: {e}", ev.seq))?;
        let Some(rec) = ledger_summary.ops.get(&receipt.op_id) else {
            // Receipt for an op aborted before reservation -> nothing to settle in ledger.
            continue;
        };
        if rec.state == OpLedgerState::WrittenOffLiability {
            continue;
        }
        let is_2xx = receipt
            .http_status
            .map(|s| (200..300).contains(&s))
            .unwrap_or(false);
        if is_2xx {
            match ledger::settle_idempotent(ledger_dir, &receipt.op_id, &receipt.billing)? {
                SettleResult::SettledNow | SettleResult::MarkedUnsettledUnknown => {
                    settled_now.push(receipt.op_id);
                }
                SettleResult::AlreadySettledIdempotent => {
                    already_settled.push(receipt.op_id);
                }
            }
        } else if rec.state == OpLedgerState::InFlightReserved {
            ledger::mark_unsettled(
                ledger_dir,
                &receipt.op_id,
                receipt.error_detail.as_deref().unwrap_or("non_2xx_receipt"),
            )?;
            settled_now.push(receipt.op_id);
        }
    }

    Ok(ReconcileReport {
        settled_from_receipts: settled_now,
        already_settled_idempotent: already_settled,
        uncertain_intents_without_receipt: unresolved,
    })
}
