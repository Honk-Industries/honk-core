//! B3 6-step execution engine: authority validation, cross-file durable intent -> atomic cap
//! reservation -> single sync HTTP dispatch -> durable receipt -> idempotent ledger settlement.
//!
//! Guarantees:
//! - Blank single-shot (`--no-store`, no budget): `1 invoke = 1 HTTP request`, zero storage I/O.
//! - `--no-store` with a configured strict budget cap STILL enforces atomic ledger reservations!
//! - Ledger op IDs cannot be reused. A fresh ID is not proof that a restored thread is current.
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
    #[serde(default)]
    pub unsettled_from_receipts: Vec<String>,
    #[serde(default)]
    pub accounting_breaches: Vec<String>,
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

/// Local byte-level estimate only. It does not bound provider transformations or hidden fees.
fn conservative_prompt_tokens_upper(messages: &[ChatMessage]) -> u64 {
    let total_bytes: usize = messages
        .iter()
        .map(|m| m.role.len() + m.content.len() + 16)
        .sum();
    (total_bytes as u64).saturating_add(64)
}

fn apply_prompt_transform_overhead(tokens: u64, overhead_bps: u32) -> Result<u64, String> {
    let factor = 10_000i128 + overhead_bps as i128;
    let numerator = (tokens as i128)
        .checked_mul(factor)
        .ok_or_else(|| "prompt transformation bound overflow".to_string())?;
    let ceiled = (numerator + 9_999) / 10_000;
    u64::try_from(ceiled).map_err(|_| "prompt transformation bound overflow".to_string())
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
    // A crash can leave a complete, reconcilable receipt but only part of
    // the conversation. Do not send a silently shortened prefix upstream.
    if let Some(last) = history.last() {
        let incomplete = match last.kind {
            ThreadEventKind::UserMessage => true,
            ThreadEventKind::DispatchReceipt => {
                let receipt: DispatchReceiptPayload =
                    serde_json::from_slice(&last.payload_bytes)
                        .map_err(|e| format!("invalid terminal receipt: {e}"))?;
                receipt.http_status.is_some_and(|s| (200..300).contains(&s))
                    && receipt.error_detail.is_none()
            }
            _ => false,
        };
        if incomplete {
            return Err("incomplete_turn: refusing continuation after partial turn commit".into());
        }
    }
    let ledger_dir_opt = cfg
        .budget
        .as_ref()
        .map(|b| Path::new(b.ledger_dir.as_str()));
    let prior_lineage = history
        .iter()
        .find(|e| e.kind == ThreadEventKind::DispatchIntent)
        .map(|e| format!("lineage-sha256:{}", sha256_hex(&e.payload_bytes)));
    let present_intents: std::collections::HashSet<String> = history
        .iter()
        .filter(|e| e.kind == ThreadEventKind::DispatchIntent)
        .map(|e| format!("intent-sha256:{}", sha256_hex(&e.payload_bytes)))
        .collect();
    if let (Some(ref lineage), Some(ld)) = (&prior_lineage, ledger_dir_opt) {
        let summary = ledger::inspect_readonly(ld)?;
        ledger::validate_lineage_authority(&summary, lineage, &present_intents)?;
    }
    let messages = assemble_messages(cfg.system_prompt.as_deref(), history, user_prompt);
    let wire = build_wire_request(&cfg.route, &messages)?;
    let req_sha = sha256_hex(&wire.body_bytes);

    // Compute conservative upper-bound reservation (`PicoUsd`) whenever budget cap is active.
    let cap_opt = cfg.validated_cap_picos()?;
    let mut prompt_tokens_upper: Option<u64> = None;
    let mut max_completion_bound: Option<u64> = None;
    let candidate_max_picos = if let Some(_cap) = cap_opt {
        if cfg.route.verified_free_or_local {
            PicoUsd::ZERO
        } else {
            let pb = cfg
                .validated_pricing_bound()?
                .ok_or_else(|| "missing pricing_bound under strict cap".to_string())?;
            let local_upper = conservative_prompt_tokens_upper(&messages);
            let pt_upper =
                apply_prompt_transform_overhead(local_upper, pb.prompt_transform_overhead_bps)?;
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
            prompt_tokens_upper = Some(pt_upper);
            max_completion_bound = Some(mt);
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

    let mut thread_ref = None;
    // STEP 2: Durably append prepared DispatchIntent to authoritative thread store (if thread enabled).
    if let Some(ref mut w) = thread_writer {
        use std::io::Read;
        let mut nonce = [0u8; 16];
        std::fs::File::open("/dev/urandom")
            .and_then(|mut f| f.read_exact(&mut nonce))
            .map_err(|e| format!("cannot identify dispatch attempt: {e}"))?;
        let intent_payload = DispatchIntentPayload {
            issued_at_unix_ns: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|e| e.to_string())?
                .as_nanos()
                .to_string(),
            attempt_nonce: sha256_hex(&nonce),
            op_id: op_id.to_string(),
            model: cfg.route.model.clone(),
            base_url: cfg.route.base_url.clone(),
            candidate_max_picos,
            request_sha256: req_sha.clone(),
            user_prompt: user_prompt.to_string(),
        };
        let bytes = serde_json::to_vec(&intent_payload)
            .map_err(|e| format!("serialize DispatchIntent: {e}"))?;
        // Bind the ledger to this thread lineage AND exact dispatch attempt.
        let lineage = prior_lineage.clone().unwrap_or_else(|| {
            format!("lineage-sha256:{}", sha256_hex(&bytes))
        });
        thread_ref = Some(format!(
            "{lineage}|intent-sha256:{}",
            sha256_hex(&bytes)
        ));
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
    if let (Some(ld), Some(cap)) = (ledger_dir_opt, cap_opt) {
        let binding = thread_ref.as_deref().unwrap_or("stateless_no_store");
        let reserve_result = match prior_lineage.as_deref() {
            Some(lineage) => ledger::reserve_atomic_with_lineage(
                ld,
                op_id,
                binding,
                candidate_max_picos,
                cap,
                Some((lineage, &present_intents)),
            ),
            None => ledger::reserve_atomic(ld, op_id, binding, candidate_max_picos, cap),
        };
        if let Err(reserve_err) = reserve_result {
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
            let mut breach_reason: Option<String> = None;
            if cap_opt.is_some() && is_2xx {
                if let Some(reported) = resp.billing.reported_cost_picos() {
                    if reported > candidate_max_picos {
                        breach_reason = Some(format!(
                            "accounting_breach:reported_cost:{} > reserved:{}",
                            reported.as_picos(),
                            candidate_max_picos.as_picos()
                        ));
                    }
                }
                if breach_reason.is_none() && !cfg.route.verified_free_or_local {
                    if let (Some(pt), Some(upper)) = (resp.prompt_tokens, prompt_tokens_upper) {
                        if pt > upper {
                            breach_reason = Some(format!(
                                "accounting_breach:reported_prompt_tokens:{pt} > upper:{upper}"
                            ));
                        }
                    }
                    if breach_reason.is_none() {
                        if let Some(mt) = max_completion_bound {
                            if let Some(ct) = resp.completion_tokens {
                                if ct > mt {
                                    breach_reason = Some(format!(
                                        "accounting_breach:reported_completion_tokens:{ct} > bound:{mt}"
                                    ));
                                }
                            }
                            if breach_reason.is_none() {
                                if let Some(rt) = resp.reasoning_tokens {
                                    if rt > mt {
                                        breach_reason = Some(format!(
                                            "accounting_breach:reported_reasoning_tokens:{rt} > bound:{mt}"
                                        ));
                                    }
                                }
                            }
                        }
                    }
                }
            }
            let receipt_error = match (final_error.clone(), breach_reason.clone()) {
                (Some(e), Some(b)) => Some(format!("{e}; {b}")),
                (Some(e), None) => Some(e),
                (None, Some(b)) => Some(b),
                (None, None) => None,
            };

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
                    error_detail: receipt_error,
                };
                let bytes = serde_json::to_vec(&receipt_payload)
                    .map_err(|e| format!("serialize DispatchReceipt: {e}"))?;
                w.append(
                    &format!("{op_id}:receipt"),
                    ThreadEventKind::DispatchReceipt,
                    Some(op_id),
                    &bytes,
                )?;
                if is_2xx && provider_escape_err.is_none() && breach_reason.is_none() {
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
            let mut recorded_breach = false;
            if let Some(ld) = ledger_dir_opt {
                if is_2xx && (final_error.is_none() || breach_reason.is_some()) {
                    match ledger::settle_idempotent_with_breach(
                        ld,
                        op_id,
                        &resp.billing,
                        breach_reason.as_deref(),
                    )? {
                        SettleResult::AccountingBreach => recorded_breach = true,
                        _ => {}
                    }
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
                if let Some(br) = breach_reason {
                    return Err(format!("{esc}; {br}"));
                }
                return Err(esc);
            }
            if let Some(br) = breach_reason {
                if !recorded_breach {
                    return Err(format!("{br} (no budget ledger configured)"));
                }
                return Err(format!(
                    "{br}; further spend blocked pending reconciliation"
                ));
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

    let _lock = store::lock_for_reconcile(thread_dir)?;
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
    let mut unsettled = Vec::new();
    let mut breaches = Vec::new();
    let mut already_settled = Vec::new();

    for (index, ev) in events.iter().enumerate() {
        if ev.kind != ThreadEventKind::DispatchReceipt {
            continue;
        }
        let receipt: DispatchReceiptPayload = serde_json::from_slice(&ev.payload_bytes)
            .map_err(|e| format!("decode DispatchReceipt seq {}: {e}", ev.seq))?;
        if receipt.http_status.is_none() {
            // An aborted duplicate attempt cannot change the original reservation.
            continue;
        }
        let Some(rec) = ledger_summary.ops.get(&receipt.op_id) else {
            continue;
        };
        // A valid hash chain is not proof of authority. In particular, refuse
        // legacy path-only reservations and unrelated/stateless attempts.
        let intent = index
            .checked_sub(1)
            .and_then(|i| events.get(i))
            .ok_or_else(|| "receipt missing preceding intent".to_string())?;
        let lineage = events
            .iter()
            .find(|e| e.kind == ThreadEventKind::DispatchIntent)
            .map(|e| format!("lineage-sha256:{}", sha256_hex(&e.payload_bytes)))
            .ok_or_else(|| "receipt thread has no dispatch intent lineage".to_string())?;
        let id = receipt.op_id.as_str();
        if intent.kind != ThreadEventKind::DispatchIntent
            || intent.intent_id.as_deref() != Some(id)
            || ev.intent_id.as_deref() != Some(id)
            || intent.op_id != format!("{id}:intent")
            || ev.op_id != format!("{id}:receipt")
            || rec.thread_ref
                != format!(
                    "{lineage}|intent-sha256:{}",
                    sha256_hex(&intent.payload_bytes)
                )
        {
            return Err(format!("receipt does not match reservation for {id}"));
        }
        if rec.state == OpLedgerState::WrittenOffLiability {
            continue;
        }
        if rec.state == OpLedgerState::AccountingBreach {
            breaches.push(receipt.op_id);
            continue;
        }
        let is_2xx = receipt
            .http_status
            .map(|s| (200..300).contains(&s))
            .unwrap_or(false);
        let breach_detail = receipt
            .error_detail
            .as_deref()
            .filter(|s| s.contains("accounting_breach"));
        if is_2xx && (receipt.error_detail.is_none() || breach_detail.is_some()) {
            match ledger::settle_idempotent_with_breach(
                ledger_dir,
                &receipt.op_id,
                &receipt.billing,
                breach_detail,
            )? {
                SettleResult::MarkedUnsettledUnknown => unsettled.push(receipt.op_id),
                SettleResult::SettledNow => {
                    settled_now.push(receipt.op_id);
                }
                SettleResult::AlreadySettledIdempotent => {
                    already_settled.push(receipt.op_id);
                }
                SettleResult::AccountingBreach => breaches.push(receipt.op_id),
            }
        } else if rec.state == OpLedgerState::InFlightReserved {
            ledger::mark_unsettled(
                ledger_dir,
                &receipt.op_id,
                receipt.error_detail.as_deref().unwrap_or("non_2xx_receipt"),
            )?;
            unsettled.push(receipt.op_id);
        } else if rec.state == OpLedgerState::UnsettledLiability {
            unsettled.push(receipt.op_id);
        }
    }

    Ok(ReconcileReport {
        settled_from_receipts: settled_now,
        unsettled_from_receipts: unsettled,
        accounting_breaches: breaches,
        already_settled_idempotent: already_settled,
        uncertain_intents_without_receipt: unresolved,
    })
}
