//! Strict fail-closed JSON configuration loader (ADR-0005, ADR-0006, Astra §4).
//!
//! Single canonical config format (JSON):
//! - Rejects duplicate keys at ANY nesting depth BEFORE lossy map conversion.
//! - Rejects unknown keys fail-closed (`#[serde(deny_unknown_fields)]`).
//! - The key comes only from the private file named in the config, never from the environment.

use crate::money::PicoUsd;
use serde::de::{self, Deserializer, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::path::{Component, Path};

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkeinConfig {
    pub route: RouteConfig,
    #[serde(default)]
    pub system_prompt: Option<String>,
    #[serde(default)]
    pub budget: Option<BudgetConfig>,
    #[serde(default)]
    pub authority: AuthorityConfig,
    #[serde(default)]
    pub tools: Option<ToolsConfig>,
    #[serde(default)]
    pub policy: Option<PolicyConfig>,
    /// What shell commands may touch. Without it there is no `exec` tool.
    #[serde(default)]
    pub view: Option<ViewConfig>,
    #[serde(default)]
    pub execution: Option<ExecutionConfig>,
    #[serde(default)]
    pub limits: Option<RunLimitsConfig>,
    /// When to stop spending on a remote metered route (default: warn at $1, stop at $5).
    #[serde(default)]
    pub stop: Option<StopConfig>,
}

/// A heuristic brake per thread, not a cap (`I-7`). Only the provider's own key limit is one.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StopConfig {
    #[serde(default = "default_warn_usd")]
    pub warn_usd: String,
    #[serde(default = "default_stop_usd")]
    pub stop_usd: String,
}

fn default_warn_usd() -> String {
    "1.00".to_string()
}

fn default_stop_usd() -> String {
    "5.00".to_string()
}

impl Default for StopConfig {
    fn default() -> Self {
        Self { warn_usd: default_warn_usd(), stop_usd: default_stop_usd() }
    }
}

impl StopConfig {
    /// The warning and the stop line.
    pub fn amounts(&self) -> Result<(PicoUsd, PicoUsd), String> {
        let warn = PicoUsd::parse_decimal_str(&self.warn_usd, false)?;
        let stop = PicoUsd::parse_decimal_str(&self.stop_usd, false)?;
        if stop.is_zero() || warn > stop {
            return Err("stop.stop_usd must be positive and not below stop.warn_usd".to_string());
        }
        Ok((warn, stop))
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolsConfig {
    #[serde(default)]
    pub read: Option<ReadToolConfig>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadToolConfig {
    pub enabled: bool,
    /// Hard maximum file size in bytes (default 65_536; hard ceiling 1_048_576).
    #[serde(default = "default_max_file_bytes")]
    pub max_file_bytes: u64,
    /// Hard maximum UTF-8 output bytes returned to the model (default 16_384; <= max_file_bytes).
    #[serde(default = "default_max_output_bytes")]
    pub max_output_bytes: usize,
}

fn default_max_file_bytes() -> u64 {
    65_536
}

fn default_max_output_bytes() -> usize {
    16_384
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyAction {
    Allow,
    Ask,
    Deny,
}

fn default_policy_deny() -> PolicyAction {
    PolicyAction::Deny
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolicyConfig {
    #[serde(default = "default_policy_deny")]
    pub default_action: PolicyAction,
    #[serde(default)]
    pub read_allow: Vec<String>,
    #[serde(default)]
    pub read_ask: Vec<String>,
    #[serde(default)]
    pub read_deny: Vec<String>,
    #[serde(default)]
    pub hard_deny: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ViewConfig {
    /// Absolute paths of the folders commands may read. Commands start in the first.
    pub read: Vec<String>,
    /// Limit for one command, in seconds (default 60; 1..=600).
    #[serde(default = "default_command_timeout_s")]
    pub timeout_seconds: u64,
    /// Output kept from one command, in bytes (default 16_384; 256..=262_144).
    #[serde(default = "default_max_output_bytes")]
    pub max_output_bytes: usize,
    /// `read` holds paths as they really are. If one leads elsewhere by now, nothing is run.
    #[serde(skip)]
    pub resolved: bool,
}

fn default_command_timeout_s() -> u64 {
    60
}

impl ViewConfig {
    fn validate(&self) -> Result<(), String> {
        if self.read.is_empty() || self.read.iter().any(|f| !Path::new(f).is_absolute()) {
            return Err("view.read must name at least one folder, by absolute path".to_string());
        }
        if !(1..=600).contains(&self.timeout_seconds) {
            return Err(format!("view.timeout_seconds out of bounds (1..=600): {}", self.timeout_seconds));
        }
        if !(256..=262_144).contains(&self.max_output_bytes) {
            return Err(format!(
                "view.max_output_bytes out of bounds (256..=262144): {}",
                self.max_output_bytes
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionBackendKind {
    Seatbelt,
    Capsicum,
    Landlock,
    Disabled,
}

impl ExecutionBackendKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Seatbelt => "seatbelt",
            Self::Capsicum => "capsicum",
            Self::Landlock => "landlock",
            Self::Disabled => "disabled",
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExecutionConfig {
    pub backend: ExecutionBackendKind,
    /// Per-tool wall timeout in seconds (default 10; 1..=120).
    #[serde(default = "default_tool_timeout_s")]
    pub tool_timeout_seconds: u64,
}

fn default_tool_timeout_s() -> u64 {
    10
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunLimitsConfig {
    /// Max HTTP inference requests in one run (default 2; 1..=200).
    #[serde(default = "default_max_requests")]
    pub max_requests: u32,
    /// Max confined tool executions in one run (default 1; 1..=500).
    #[serde(default = "default_max_tool_calls")]
    pub max_tool_calls: u32,
    /// Max total wall-clock seconds for the run (default 30; 1..=1800).
    #[serde(default = "default_max_wall_seconds")]
    pub max_wall_seconds: u64,
}

impl Default for RunLimitsConfig {
    fn default() -> Self {
        Self {
            max_requests: default_max_requests(),
            max_tool_calls: default_max_tool_calls(),
            max_wall_seconds: default_max_wall_seconds(),
        }
    }
}

fn default_max_requests() -> u32 {
    2
}

fn default_max_tool_calls() -> u32 {
    1
}

fn default_max_wall_seconds() -> u64 {
    30
}

/// The only address a ChatGPT plan token may be sent to.
const PLAN_BASE_URL: &str = "https://api.openai.com/v1";

/// How a route is paid for (`I-6`). It is always stated, never guessed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Billing {
    /// A request can cost money.
    Metered,
    /// Each request uses a ChatGPT plan's allowance (`ADR-0009`).
    Subscription,
    /// No provider is paid. Loopback only.
    Local,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RouteConfig {
    /// Base URL, e.g. `http://127.0.0.1:8080/v1` or `https://openrouter.ai/api/v1`.
    pub base_url: String,
    /// Exact pinned model identifier (never inferred).
    pub model: String,
    pub billing: Billing,
    /// The model name a reply must carry, if the provider reports it differently from `model`.
    #[serde(default)]
    pub expected_response_model: Option<String>,
    /// Optional explicit upstream provider allowlist (`provider.only`).
    #[serde(default)]
    pub provider_only: Vec<String>,
    /// Expected upstream `response.provider` value for post-response escape verification.
    #[serde(default)]
    pub expected_response_provider: Option<String>,
    /// Absolute path of a file that holds only the key and that only its owner can read.
    #[serde(default)]
    pub credential_file: Option<String>,
    /// The day the owner confirmed that ChatGPT credits cannot pay for this app's requests
    /// (`YYYY-MM-DD`). Required on a subscription route, because Skein cannot check it.
    #[serde(default)]
    pub credits_blocked_on: Option<String>,
    /// How much the model should reason. For a ChatGPT plan and for OpenRouter, which say how.
    #[serde(default)]
    pub reasoning_effort: Option<String>,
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

impl RouteConfig {
    /// Where requests, and any key, may go.
    fn validate_destination(&self) -> Result<(), String> {
        if self.credential_file.as_deref().is_some_and(|p| !Path::new(p).is_absolute()) {
            return Err("route.credential_file must be an absolute path".to_string());
        }
        let pins = self.provider_only.iter();
        let pins = pins.chain(&self.expected_response_provider).chain(&self.expected_response_model);
        if pins.into_iter().any(|p| p.trim().is_empty()) {
            return Err("a pinned provider or model name must not be blank".to_string());
        }
        // The HTTP client parses this URL again. Plain characters leave nothing to read two ways.
        let plain = |b: u8| b.is_ascii_alphanumeric() || b"-._~/:[]".contains(&b);
        if !self.base_url.bytes().all(plain) || self.base_url.split('/').any(|p| p == "..") {
            return Err("route.base_url may hold only a host, a port and a plain path".to_string());
        }
        if self.billing == Billing::Subscription {
            return self.validate_subscription();
        }
        if self.credits_blocked_on.is_some() {
            return Err("credits_blocked_on is for subscription routes".into());
        }
        self.validate_effort()?;
        if self.reasoning_effort.is_some() && self.provider_only.is_empty() {
            return Err("reasoning_effort needs a subscription route, or an OpenRouter route with route.provider_only".into());
        }
        if is_loopback_base_url(&self.base_url) {
            return Ok(());
        }
        let authority = self
            .base_url
            .strip_prefix("https://")
            .ok_or("route.base_url must use https:// unless it is a loopback address")?
            .split('/')
            .next()
            .unwrap_or("");
        if authority.is_empty() {
            return Err("route.base_url must name a host".to_string());
        }
        if self.billing == Billing::Local {
            return Err("route.billing \"local\" is only for loopback addresses".to_string());
        }
        if self.credential_file.is_none() {
            return Err("a metered route needs route.credential_file".to_string());
        }
        let host = authority.split(':').next().unwrap_or("").trim_end_matches('.');
        let host = host.to_ascii_lowercase();
        if (host == "openrouter.ai" || host.ends_with(".openrouter.ai"))
            && (self.provider_only.is_empty() || self.expected_response_provider.is_none())
        {
            return Err("an OpenRouter route needs route.provider_only and \
                        route.expected_response_provider, or it could be served by anyone"
                .to_string());
        }
        Ok(())
    }

    fn validate_effort(&self) -> Result<(), String> {
        let effort = self.reasoning_effort.as_deref();
        if effort.is_some_and(|e| e.is_empty() || !e.bytes().all(|b| b.is_ascii_lowercase())) {
            return Err("route.reasoning_effort must be a plain word such as \"low\"".to_string());
        }
        Ok(())
    }

    /// Settings this API does not accept are refused, never dropped silently.
    fn validate_subscription(&self) -> Result<(), String> {
        if self.base_url.trim_end_matches('/') != PLAN_BASE_URL && !is_loopback_base_url(&self.base_url)
        {
            return Err(format!("a subscription route must use {PLAN_BASE_URL}"));
        }
        if self.credential_file.is_none() {
            return Err("a subscription route needs route.credential_file".to_string());
        }
        let is_date = |d: &str| {
            d.len() == 10
                && d.bytes().enumerate().all(|(i, b)| match i {
                    4 | 7 => b == b'-',
                    _ => b.is_ascii_digit(),
                })
        };
        if !self.credits_blocked_on.as_deref().is_some_and(is_date) {
            return Err("a subscription route needs route.credits_blocked_on: the date (YYYY-MM-DD) \
                        you confirmed in ChatGPT that apps may not use credits, that this app's \
                        limit is below 100%, and that automatic credit purchases are off"
                .to_string());
        }
        self.validate_effort()?;
        for (set, name) in [
            (self.max_tokens.is_some(), "max_tokens"),
            (self.pricing_bound.is_some(), "pricing_bound"),
            (self.disable_provider_cache, "disable_provider_cache"),
            (!self.provider_only.is_empty(), "provider_only"),
            (self.expected_response_provider.is_some(), "expected_response_provider"),
        ] {
            if set {
                return Err(format!("route.{name} does not apply to a subscription route"));
            }
        }
        if !self.stream {
            return Err("a subscription route needs route.stream: true".to_string());
        }
        Ok(())
    }
}

impl SkeinConfig {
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
        let cfg: SkeinConfig =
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
        if self.route.timeout_seconds == 0 || self.route.timeout_seconds > 600 {
            return Err(format!(
                "route.timeout_seconds out of bounds (1..=600): {}",
                self.route.timeout_seconds
            ));
        }
        if self.route.billing == Billing::Subscription && self.budget.is_some() {
            return Err("a subscription route spends no money per request, so a budget would \
                        protect nothing; use limits.max_requests"
                .to_string());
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
            // Strict cap requires bounded pricing AND bounded max_tokens unless nobody is paid.
            if self.route.billing != Billing::Local {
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
        self.route.validate_destination()?;
        if let Some(stop) = &self.stop {
            stop.amounts()?;
            if !self.spends_money() {
                return Err("stop is about money, and this route spends none; use limits".to_string());
            }
        }

        if let Some(ref tools) = self.tools {
            if let Some(ref r) = tools.read {
                if r.max_file_bytes == 0 || r.max_file_bytes > 1_048_576 {
                    return Err(format!(
                        "tools.read.max_file_bytes out of bounds (1..=1048576): {}",
                        r.max_file_bytes
                    ));
                }
                if r.max_output_bytes == 0 || (r.max_output_bytes as u64) > r.max_file_bytes {
                    return Err(format!(
                        "tools.read.max_output_bytes must be 1..=max_file_bytes ({}): {}",
                        r.max_file_bytes, r.max_output_bytes
                    ));
                }
            }
        }
        if let Some(ref p) = self.policy {
            validate_policy_config(p)?;
        }
        if let Some(ref ex) = self.execution {
            if ex.tool_timeout_seconds == 0 || ex.tool_timeout_seconds > 120 {
                return Err(format!(
                    "execution.tool_timeout_seconds out of bounds (1..=120): {}",
                    ex.tool_timeout_seconds
                ));
            }
        }
        if let Some(ref lim) = self.limits {
            if lim.max_requests == 0 || lim.max_requests > 200 {
                return Err(format!(
                    "limits.max_requests out of bounds (1..=200): {}",
                    lim.max_requests
                ));
            }
            if lim.max_tool_calls == 0 || lim.max_tool_calls > 500 {
                return Err(format!(
                    "limits.max_tool_calls out of bounds (1..=500): {}",
                    lim.max_tool_calls
                ));
            }
            if lim.max_wall_seconds == 0 || lim.max_wall_seconds > 1800 {
                return Err(format!(
                    "limits.max_wall_seconds out of bounds (1..=1800): {}",
                    lim.max_wall_seconds
                ));
            }
        }

        if let Some(view) = &self.view {
            view.validate()?;
        }
        if self.read_tool_enabled() {
            if self.policy.is_none() {
                return Err(
                    "tools_require_explicit_policy: policy block is mandatory when tools are enabled"
                        .to_string(),
                );
            }
            let ex = self.execution.as_ref().ok_or_else(|| {
                "tools_require_explicit_execution_backend: execution block is mandatory when tools are enabled"
                    .to_string()
            })?;
            crate::sandbox::ensure_backend_supported(ex.backend)?;
        }
        Ok(())
    }

    /// Whether requests can cost money at a provider.
    pub fn spends_money(&self) -> bool {
        self.route.billing == Billing::Metered && !is_loopback_base_url(&self.route.base_url)
    }

    /// Whether the model may run anything on this computer.
    pub fn tools_enabled(&self) -> bool {
        self.read_tool_enabled() || self.view.is_some()
    }

    pub fn read_tool_enabled(&self) -> bool {
        self.tools
            .as_ref()
            .and_then(|t| t.read.as_ref())
            .is_some_and(|r| r.enabled)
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

fn validate_policy_config(p: &PolicyConfig) -> Result<(), String> {
    if p.default_action == PolicyAction::Allow {
        return Err(
            "invalid_policy: policy.default_action cannot be 'allow' (fail closed; use explicit read_allow)"
                .to_string(),
        );
    }
    let check_entry = |field: &str, entry: &str, require_abs: bool| -> Result<(), String> {
        if entry.trim().is_empty()
            || entry
                .bytes()
                .any(|b| b == 0 || b == b'\n' || b == b'\r' || b.is_ascii_control())
        {
            return Err(format!(
                "invalid_policy: malformed pattern in policy.{field}: {entry:?}"
            ));
        }
        let path = Path::new(entry);
        if require_abs && !path.is_absolute() {
            return Err(format!(
                "invalid_policy: policy.{field} must contain absolute paths: {entry:?}"
            ));
        }
        if path.components().any(|c| matches!(c, Component::ParentDir)) {
            return Err(format!(
                "invalid_policy: traversal '..' forbidden in policy.{field}: {entry:?}"
            ));
        }
        Ok(())
    };
    for e in &p.read_allow {
        check_entry("read_allow", e, true)?;
    }
    for e in &p.read_ask {
        check_entry("read_ask", e, false)?;
    }
    for e in &p.read_deny {
        check_entry("read_deny", e, false)?;
    }
    for e in &p.hard_deny {
        check_entry("hard_deny", e, false)?;
    }
    Ok(())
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
