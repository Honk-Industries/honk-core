//! Strict fail-closed JSON configuration loader (ADR-0005, ADR-0006, Astra §4).
//!
//! Single canonical config format (JSON):
//! - Rejects duplicate keys at ANY nesting depth BEFORE lossy map conversion.
//! - Rejects unknown keys fail-closed (`#[serde(deny_unknown_fields)]`).
//! - Zero ambient credential harvesting: API key is sourced ONLY from an explicit
//!   `api_key_env` var named in config (or empty when `is_free_or_local = true`).

use crate::money::PicoUsd;
use serde::de::{self, Deserializer, MapAccess, SeqAccess, Visitor};
use serde::Deserialize;
use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HonkConfig {
    pub route: RouteConfig,
    #[serde(default)]
    pub system_prompt: Option<String>,
    #[serde(default)]
    pub budget: Option<BudgetConfig>,
    #[serde(default)]
    pub authority: AuthorityConfig,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RouteConfig {
    /// Base URL, e.g. `http://127.0.0.1:8080/v1` or `https://openrouter.ai/api/v1`.
    pub base_url: String,
    /// Exact pinned model identifier (never inferred).
    pub model: String,
    /// Optional explicit upstream provider allowlist (`provider.only`).
    #[serde(default)]
    pub provider_only: Vec<String>,
    /// Expected upstream `response.provider` value for post-response escape verification.
    #[serde(default)]
    pub expected_response_provider: Option<String>,
    /// Must be false (fail closed if omitted or true when pinning!).
    #[serde(default)]
    pub allow_fallbacks: bool,
    /// Explicit environment variable name holding the bearer token (never read ambiently without naming).
    #[serde(default)]
    pub api_key_env: Option<String>,
    /// Explicitly marks a verified zero-cost route (e.g., local loopback MLX/mock or verified free route).
    #[serde(default)]
    pub verified_free_or_local: bool,
    /// Optional explicit max_tokens ceiling sent on the wire (required for bounded strict-cap routes).
    #[serde(default)]
    pub max_tokens: Option<u64>,
    /// Streaming mode (`stream: true` SSE vs non-streaming JSON).
    #[serde(default)]
    pub stream: bool,
    /// Send `X-OpenRouter-Cache: false` when true.
    #[serde(default)]
    pub disable_provider_cache: bool,
    /// Per-request HTTP timeout in seconds (default 90).
    #[serde(default = "default_timeout_s")]
    pub timeout_seconds: u64,
    /// Conservative pricing bounds required whenever a strict budget cap is active.
    #[serde(default)]
    pub pricing_bound: Option<PricingBoundConfig>,
}

fn default_timeout_s() -> u64 {
    90
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PricingBoundConfig {
    /// Max input USD per 1M tokens as exact decimal string (e.g. `"0.0375"`).
    pub input_usd_per_1m: String,
    /// Max output/reasoning USD per 1M tokens as exact decimal string (e.g. `"0.30"`).
    pub output_usd_per_1m: String,
    /// Optional fixed per-request fee USD as exact decimal string (default `"0.00"`).
    #[serde(default = "default_zero_usd")]
    pub per_request_usd: String,
    /// Safety buffer in basis points (default 1500 = +15%, rounded UP).
    #[serde(default = "default_buffer_bps")]
    pub safety_buffer_bps: u32,
    /// Explicit upper bound on provider-side prompt-token expansion/transformation in basis points
    /// (e.g. `0` for a loopback route with no prompt rewriting). Required fail-closed: omitted
    /// values are not treated as zero.
    pub prompt_transform_overhead_bps: u32,
    /// Maximum prompt tokens permitted when estimating upper bound (fail closed if exceeded).
    #[serde(default = "default_max_prompt_tokens")]
    pub max_prompt_tokens: u64,
}

fn default_zero_usd() -> String {
    "0.00".to_string()
}

fn default_buffer_bps() -> u32 {
    1500
}

fn default_max_prompt_tokens() -> u64 {
    131_072
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BudgetConfig {
    /// Strict cumulative USD cap for the workspace ledger (exact decimal string, e.g. `"1.50"`).
    pub cap_usd: String,
    /// Directory holding the authoritative budget-domain ledger (`ledger.hlog` + `ledger.lock`).
    pub ledger_dir: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuthorityConfig {
    /// Explicit dispatch authorization flag; setting false revokes spend/dispatch authority while
    /// leaving read-only `inspect` and `ledger status` functional (B3).
    #[serde(default = "default_true")]
    pub allow_dispatch: bool,
    /// Explicit ledger reconciliation / write-off authorization flag.
    #[serde(default = "default_true")]
    pub allow_reconcile: bool,
}

impl Default for AuthorityConfig {
    fn default() -> Self {
        Self {
            allow_dispatch: true,
            allow_reconcile: true,
        }
    }
}

fn default_true() -> bool {
    true
}

/// Validated pricing bounds parsed into exact `PicoUsd`.
#[derive(Debug, Clone, Copy)]
pub struct ValidatedPricingBound {
    pub input_picos_per_1m: PicoUsd,
    pub output_picos_per_1m: PicoUsd,
    pub per_request_picos: PicoUsd,
    pub safety_buffer_bps: u32,
    pub prompt_transform_overhead_bps: u32,
    pub max_prompt_tokens: u64,
}

/// Only loopback/local routes can use strict caps; live provider routes have no verified
/// complete billing envelope and must dispatch without a strict cap.
pub fn is_loopback_base_url(base_url: &str) -> bool {
    let Some(rest) = base_url
        .strip_prefix("http://")
        .or_else(|| base_url.strip_prefix("https://"))
    else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return false;
    }
    let valid_port = |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
    if let Some(after_bracket) = authority.strip_prefix('[') {
        let Some((host, tail)) = after_bracket.split_once(']') else {
            return false;
        };
        if host != "::1" {
            return false;
        }
        if tail.is_empty() {
            return true;
        }
        return tail
            .strip_prefix(':')
            .map(valid_port)
            .unwrap_or(false);
    }
    let mut parts = authority.split(':');
    let Some(host) = parts.next() else {
        return false;
    };
    let port = parts.next();
    if parts.next().is_some() {
        return false;
    }
    if let Some(p) = port {
        if !valid_port(p) {
            return false;
        }
    }
    host == "127.0.0.1" || host.eq_ignore_ascii_case("localhost")
}

impl HonkConfig {
    /// Load and strictly validate a JSON config file, rejecting duplicate keys and unknown fields.
    pub fn load_from_path(path: &Path) -> Result<Self, String> {
        let raw = fs::read_to_string(path)
            .map_err(|e| format!("failed to read config {}: {e}", path.display()))?;
        Self::parse_strict_json(&raw)
    }

    pub fn parse_strict_json(raw: &str) -> Result<Self, String> {
        // Pass 1: fail-closed duplicate-key structural check across the entire JSON tree
        validate_no_duplicate_json_keys(raw)?;
        // Pass 2: deserialize with #[serde(deny_unknown_fields)]
        let cfg: HonkConfig =
            serde_json::from_str(raw).map_err(|e| format!("invalid config schema: {e}"))?;
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.route.base_url.trim().is_empty()
            || !(self.route.base_url.starts_with("http://")
                || self.route.base_url.starts_with("https://"))
        {
            return Err(format!(
                "invalid route.base_url (must start with http:// or https://): {:?}",
                self.route.base_url
            ));
        }
        if self.route.model.trim().is_empty() {
            return Err("route.model must be non-empty".to_string());
        }
        if !self.route.provider_only.is_empty() && self.route.allow_fallbacks {
            return Err(
                "route.allow_fallbacks must be false when route.provider_only is pinned"
                    .to_string(),
            );
        }
        if self.route.timeout_seconds == 0 || self.route.timeout_seconds > 600 {
            return Err(format!(
                "route.timeout_seconds out of bounds (1..=600): {}",
                self.route.timeout_seconds
            ));
        }
        if let Some(ref b) = self.budget {
            if !is_loopback_base_url(&self.route.base_url) {
                return Err(
                    "strict_budget_unavailable_for_live_route: no verified complete provider billing envelope; live routes must dispatch without a strict cap"
                        .to_string(),
                );
            }
            let cap = PicoUsd::parse_decimal_str(&b.cap_usd, false)?;
            if cap.is_zero() {
                return Err("budget.cap_usd must be strictly positive".to_string());
            }
            if b.ledger_dir.trim().is_empty() {
                return Err("budget.ledger_dir must be non-empty".to_string());
            }
            // Strict cap requires bounded pricing AND bounded max_tokens unless route is verified free/local!
            if !self.route.verified_free_or_local {
                let pb = self.route.pricing_bound.as_ref().ok_or_else(|| {
                    "strict budget cap requires route.pricing_bound (fail closed on unpriced route)"
                        .to_string()
                })?;
                let bound = parse_pricing_bound(pb)?;
                if bound.input_picos_per_1m.is_zero()
                    && bound.output_picos_per_1m.is_zero()
                    && bound.per_request_picos.is_zero()
                {
                    return Err("paid strict route cannot reserve zero".into());
                }
                let mt = self.route.max_tokens.ok_or_else(|| {
                    "strict budget cap requires route.max_tokens (fail closed on unbounded completion)"
                        .to_string()
                })?;
                if mt == 0 {
                    return Err("route.max_tokens must be > 0".to_string());
                }
            }
        } else if let Some(ref pb) = self.route.pricing_bound {
            let _ = parse_pricing_bound(pb)?;
        }
        Ok(())
    }

    pub fn validated_pricing_bound(&self) -> Result<Option<ValidatedPricingBound>, String> {
        match self.route.pricing_bound {
            Some(ref pb) => Ok(Some(parse_pricing_bound(pb)?)),
            None => Ok(None),
        }
    }

    pub fn validated_cap_picos(&self) -> Result<Option<PicoUsd>, String> {
        match self.budget {
            Some(ref b) => Ok(Some(PicoUsd::parse_decimal_str(&b.cap_usd, false)?)),
            None => Ok(None),
        }
    }
}

fn parse_pricing_bound(pb: &PricingBoundConfig) -> Result<ValidatedPricingBound, String> {
    let input_picos_per_1m = PicoUsd::parse_decimal_str(&pb.input_usd_per_1m, true)?;
    let output_picos_per_1m = PicoUsd::parse_decimal_str(&pb.output_usd_per_1m, true)?;
    let per_request_picos = PicoUsd::parse_decimal_str(&pb.per_request_usd, true)?;
    if pb.max_prompt_tokens == 0 {
        return Err("pricing_bound.max_prompt_tokens must be > 0".to_string());
    }
    Ok(ValidatedPricingBound {
        input_picos_per_1m,
        output_picos_per_1m,
        per_request_picos,
        safety_buffer_bps: pb.safety_buffer_bps,
        prompt_transform_overhead_bps: pb.prompt_transform_overhead_bps,
        max_prompt_tokens: pb.max_prompt_tokens,
    })
}

/// Zero-loss structural visitor verifying no JSON object anywhere in `raw` contains duplicate keys.
pub fn validate_no_duplicate_json_keys(raw: &str) -> Result<(), String> {
    struct NoDupValue;

    impl<'de> Deserialize<'de> for NoDupValue {
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            struct V;
            impl<'de> Visitor<'de> for V {
                type Value = NoDupValue;
                fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                    f.write_str("any valid JSON value without duplicate object keys")
                }
                fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                    Ok(NoDupValue)
                }
                fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                    Ok(NoDupValue)
                }
                fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                    Ok(NoDupValue)
                }
                fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                    Ok(NoDupValue)
                }
                fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
                    Ok(NoDupValue)
                }
                fn visit_unit<E>(self) -> Result<Self::Value, E> {
                    Ok(NoDupValue)
                }
                fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                    while seq.next_element::<NoDupValue>()?.is_some() {}
                    Ok(NoDupValue)
                }
                fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                    let mut seen: HashSet<String> = HashSet::new();
                    while let Some(k) = map.next_key::<String>()? {
                        if !seen.insert(k.clone()) {
                            return Err(de::Error::custom(format!("duplicate JSON key: {k:?}")));
                        }
                        let _ = map.next_value::<NoDupValue>()?;
                    }
                    Ok(NoDupValue)
                }
            }
            deserializer.deserialize_any(V)
        }
    }

    let mut de = serde_json::Deserializer::from_str(raw);
    NoDupValue::deserialize(&mut de).map_err(|e| format!("config JSON check failed: {e}"))?;
    de.end()
        .map_err(|e| format!("trailing characters in config JSON: {e}"))?;
    Ok(())
}
