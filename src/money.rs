//! Exact checked scaled-integer USD accounting (B5, ADR-0003, ADR-0006).
//!
//! Scale: 1 USD = 1_000_000_000_000 pico-dollars (`PICO_PER_USD = 10^12`).
//! Every monetary calculation uses checked `i128` arithmetic — zero floating-point
//! rounding drift across aggregation, and conservative upward (ceiling) rounding
//! for pre-dispatch spending reservations.
//!
//! Strictly distinguishes:
//! - `BillingStatus::VerifiedZero`: explicitly verified $0.00 (free/local/100%-cache-free route).
//! - `BillingStatus::Settled(PicoUsd)`: provider-reported positive settled `usage.cost`.
//! - `BillingStatus::Unknown(reason)`: missing, malformed, negative, or ambiguous cost (never 0.0!).

use serde::de::{self, Deserializer, Visitor};
use serde::{Deserialize, Serialize, Serializer};
use std::fmt;

pub const PICO_PER_USD: i128 = 1_000_000_000_000;
const DECIMALS: usize = 12;

/// Non-negative exact USD amount represented in pico-dollars (`10^-12 USD`).
///
/// Serializes as an exact unsigned 64-bit integer when `<= u64::MAX` (~$18.44M) or as an
/// exact base-10 integer string for larger `i128` values, avoiding `serde`'s internal
/// `Content` `i128` limitation inside internally tagged enums (`LedgerEntry`, `BillingOutcome`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PicoUsd(i128);

impl Serialize for PicoUsd {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if let Ok(v) = u64::try_from(self.0) {
            serializer.serialize_u64(v)
        } else {
            serializer.serialize_str(&self.0.to_string())
        }
    }
}

impl<'de> Deserialize<'de> for PicoUsd {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct PicoVisitor;
        impl<'de> Visitor<'de> for PicoVisitor {
            type Value = PicoUsd;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a non-negative integer pico-dollar count (u64 or integer string)")
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Self::Value, E> {
                Ok(PicoUsd(v as i128))
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Self::Value, E> {
                PicoUsd::from_picos(v as i128).map_err(E::custom)
            }
            fn visit_str<E: de::Error>(self, s: &str) -> Result<Self::Value, E> {
                let n: i128 = s
                    .trim()
                    .parse()
                    .map_err(|_| E::custom(format!("invalid pico integer string: {s:?}")))?;
                PicoUsd::from_picos(n).map_err(E::custom)
            }
        }
        deserializer.deserialize_any(PicoVisitor)
    }
}

impl PicoUsd {
    pub const ZERO: Self = Self(0);

    pub fn from_picos(picos: i128) -> Result<Self, String> {
        if picos < 0 {
            return Err(format!("negative USD amount rejected: {picos} picos"));
        }
        Ok(Self(picos))
    }

    pub fn as_picos(self) -> i128 {
        self.0
    }

    pub fn is_zero(self) -> bool {
        self.0 == 0
    }

    pub fn checked_add(self, rhs: Self) -> Result<Self, String> {
        self.0
            .checked_add(rhs.0)
            .ok_or_else(|| "PicoUsd addition overflow".to_string())
            .map(Self)
    }

    pub fn checked_sub(self, rhs: Self) -> Result<Self, String> {
        let diff = self
            .0
            .checked_sub(rhs.0)
            .ok_or_else(|| "PicoUsd subtraction overflow".to_string())?;
        if diff < 0 {
            return Err(format!(
                "PicoUsd underflow: {} - {}",
                self.to_decimal_string(),
                rhs.to_decimal_string()
            ));
        }
        Ok(Self(diff))
    }

    /// Parse an exact decimal USD string (e.g. `"0.000007725"`, `"1.50"`, `"7.725e-6"`)
    /// into pico-dollars. Fails closed on negative, NaN, Inf, non-decimal, or precision > 12 digits
    /// unless `ceil_round` is true (conservative upward rounding for bounds/reservations).
    pub fn parse_decimal_str(raw: &str, ceil_round: bool) -> Result<Self, String> {
        let s = raw.trim();
        if s.is_empty() {
            return Err("empty USD string".to_string());
        }
        if s.starts_with('-') {
            return Err(format!("negative USD rejected: {s:?}"));
        }
        let s = s.strip_prefix('+').unwrap_or(s);
        let lower = s.to_ascii_lowercase();
        if lower == "nan" || lower == "inf" || lower == "infinity" {
            return Err(format!("non-finite USD rejected: {s:?}"));
        }

        // Split optional scientific exponent (e.g. "7.725e-6")
        let (mantissa, exp_val): (&str, i32) = if let Some(idx) = lower.find('e') {
            let m = &s[..idx];
            let e_str = &s[(idx + 1)..];
            let e: i32 = e_str
                .parse()
                .map_err(|_| format!("malformed USD exponent: {s:?}"))?;
            if !(-30..=18).contains(&e) {
                return Err(format!("USD exponent out of safe range: {s:?}"));
            }
            (m, e)
        } else {
            (s, 0)
        };

        let (int_part, frac_part) = match mantissa.split_once('.') {
            Some((a, b)) => (a, b),
            None => (mantissa, ""),
        };
        if (int_part.is_empty() && frac_part.is_empty())
            || !int_part.bytes().all(|b| b.is_ascii_digit())
            || !frac_part.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(format!("malformed decimal USD: {s:?}"));
        }

        // Combine digits and track decimal shift relative to 10^-12
        let mut digits = String::with_capacity(int_part.len() + frac_part.len());
        digits.push_str(int_part);
        digits.push_str(frac_part);
        let digits_trimmed = digits.trim_start_matches('0');
        if digits_trimmed.is_empty() {
            return Ok(Self::ZERO);
        }

        // Value = int(digits_trimmed) * 10^(exp_val - frac_part.len())
        // In picos = int(digits_trimmed) * 10^(exp_val - frac_part.len() + 12)
        let shift: i32 = exp_val - (frac_part.len() as i32) + (DECIMALS as i32);

        if shift >= 0 {
            let mut val: i128 = digits_trimmed
                .parse()
                .map_err(|_| format!("USD integer overflow: {s:?}"))?;
            for _ in 0..shift {
                val = val
                    .checked_mul(10)
                    .ok_or_else(|| format!("USD scale overflow: {s:?}"))?;
            }
            Ok(Self(val))
        } else {
            let drop_digits = (-shift) as usize;
            if drop_digits >= digits_trimmed.len() {
                // Entire non-zero value is strictly between 0 and 1 pico-dollar
                return if ceil_round {
                    Ok(Self(1))
                } else {
                    Err(format!("USD precision finer than 1e-12 rejected: {s:?}"))
                };
            }
            let keep_len = digits_trimmed.len() - drop_digits;
            let keep_str = &digits_trimmed[..keep_len];
            let dropped_str = &digits_trimmed[keep_len..];
            let has_nonzero_dropped = dropped_str.bytes().any(|b| b != b'0');
            if has_nonzero_dropped && !ceil_round {
                return Err(format!("USD precision finer than 1e-12 rejected: {s:?}"));
            }
            let mut val: i128 = keep_str
                .parse()
                .map_err(|_| format!("USD integer overflow: {s:?}"))?;
            if has_nonzero_dropped && ceil_round {
                val = val
                    .checked_add(1)
                    .ok_or_else(|| format!("USD ceiling overflow: {s:?}"))?;
            }
            Ok(Self(val))
        }
    }

    /// Parse from a `serde_json::Value` (number or exact decimal string), failing closed
    /// on booleans, nulls, negatives, NaN/Inf, or excessive values.
    pub fn from_json_value(v: &serde_json::Value, ceil_round: bool) -> Result<Self, String> {
        match v {
            serde_json::Value::Number(n) => Self::parse_decimal_str(&n.to_string(), ceil_round),
            serde_json::Value::String(s) => Self::parse_decimal_str(s, ceil_round),
            other => Err(format!(
                "expected numeric or decimal-string USD, got {other}"
            )),
        }
    }

    /// Canonical exact decimal string (trimmed trailing fractional zeros, minimum 2 digits if zero -> "0.00").
    pub fn to_decimal_string(self) -> String {
        let whole = self.0 / PICO_PER_USD;
        let frac = self.0 % PICO_PER_USD;
        if frac == 0 {
            return format!("{whole}.00");
        }
        let frac_full = format!("{frac:012}");
        let trimmed = frac_full.trim_end_matches('0');
        if trimmed.len() < 2 {
            format!("{whole}.{trimmed:0<2}")
        } else {
            format!("{whole}.{trimmed}")
        }
    }
}

impl fmt::Display for PicoUsd {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "${}", self.to_decimal_string())
    }
}

/// Explicit billing classification (ADR-0003, B5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum BillingOutcome {
    /// Explicitly verified $0.00 (e.g., local inference, verified free tier, or 100% free cache hit).
    VerifiedZero { reason: String },
    /// The route bills no money per request (`ADR-0009`). Not a cost of zero.
    NotMetered,
    /// Provider-reported settled non-zero `usage.cost`.
    Settled { cost_picos: PicoUsd },
    /// Missing, malformed, negative, or ambiguous billing — NEVER substituted with 0.0!
    /// If the provider reported a numeric cost that was rejected as excessive, preserve it here
    /// so accounting can record the actual reported exposure rather than clip it.
    Unknown {
        reason: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reported_cost_picos: Option<PicoUsd>,
    },
}

impl BillingOutcome {
    /// Numeric cost reported by the provider, if any (including rejected excessive costs).
    pub fn reported_cost_picos(&self) -> Option<PicoUsd> {
        match self {
            BillingOutcome::VerifiedZero { .. } => Some(PicoUsd::ZERO),
            BillingOutcome::Settled { cost_picos } => Some(*cost_picos),
            BillingOutcome::NotMetered => None,
            BillingOutcome::Unknown {
                reported_cost_picos,
                ..
            } => *reported_cost_picos,
        }
    }
}

/// Conservative upper-bound reservation calculator for per-1M-token pricing bounds.
/// Uses exact checked `i128` arithmetic with upward ceiling division:
///   ceil(tokens * rate_picos_per_1m / 1_000_000)
pub fn compute_token_cost_ceil(tokens: u64, rate_picos_per_1m: PicoUsd) -> Result<PicoUsd, String> {
    let numerator = (tokens as i128)
        .checked_mul(rate_picos_per_1m.as_picos())
        .ok_or_else(|| "token cost reservation overflow".to_string())?;
    let denom: i128 = 1_000_000;
    let ceiled = if numerator == 0 {
        0
    } else {
        numerator
            .checked_add(denom - 1)
            .ok_or_else(|| "token cost ceiling overflow".to_string())?
            / denom
    };
    PicoUsd::from_picos(ceiled)
}

/// Compute conservative pre-dispatch maximum USD reservation across prompt, completion,
/// and per-request fixed fees (plus safety buffer in basis points, rounded UP).
pub fn compute_candidate_max_picos(
    prompt_tokens_upper: u64,
    max_completion_tokens: u64,
    input_rate_picos_per_1m: PicoUsd,
    output_rate_picos_per_1m: PicoUsd,
    per_request_fee_picos: PicoUsd,
    buffer_bps: u32,
) -> Result<PicoUsd, String> {
    let in_cost = compute_token_cost_ceil(prompt_tokens_upper, input_rate_picos_per_1m)?;
    let out_cost = compute_token_cost_ceil(max_completion_tokens, output_rate_picos_per_1m)?;
    let base = in_cost
        .checked_add(out_cost)?
        .checked_add(per_request_fee_picos)?;
    let mult = 10_000i128 + (buffer_bps as i128);
    let num = base
        .as_picos()
        .checked_mul(mult)
        .ok_or_else(|| "reservation buffer overflow".to_string())?;
    let ceiled = if num == 0 {
        0
    } else {
        num.checked_add(9_999)
            .ok_or_else(|| "reservation buffer ceiling overflow".to_string())?
            / 10_000
    };
    PicoUsd::from_picos(ceiled)
}
