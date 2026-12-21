//! Declarative, fail-closed read capability policy (Phase 2A, I-4, I-13).
//!
//! Strictly orthogonal to `src/sandbox.rs`: determines *what* paths may be read,
//! never *where* or how OS confinement runs.
//!
//! Security boundary (POSIX hardlinks): multiply linked regular files (`st_nlink != 1`)
//! are rejected fail-closed on both the parent policy side (`lstat` here) and the confined
//! worker side (`fstat` on the opened fd in `src/sandbox.rs`). Pre-existing hardlinks
//! (`nlink >= 2`) inside `read_allow` therefore cannot bypass `hard_deny`. Residual POSIX
//! boundary: a local writer with write authority to both locations who links a file into
//! `read_allow` and unlinks the original `hard_deny` directory entry leaves a single-link
//! (`nlink == 1`) file, which is indistinguishable from moving or copying bytes into
//! `read_allow`. Verified in `tests/phase2a_readonly_tool.rs`.

use crate::config::{PolicyAction, PolicyConfig};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyDecision {
    Allow {
        canonical_path: PathBuf,
        matched_root: PathBuf,
    },
    Ask {
        reason: String,
    },
    Deny {
        reason: String,
    },
    HardDeny {
        reason: String,
    },
}

impl PolicyDecision {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Allow { .. } => "allow",
            Self::Ask { .. } => "ask",
            Self::Deny { .. } => "deny",
            Self::HardDeny { .. } => "hard_deny",
        }
    }
}

/// Evaluate declarative read-only policy against `requested_path`.
/// Precedence: path hygiene -> built-in & configured hard_deny -> symlink & regular-file checks
/// -> read_deny -> read_ask -> read_allow -> default_action.
pub fn evaluate_read_policy(policy: &PolicyConfig, requested_path: &str) -> PolicyDecision {
    if requested_path.trim().is_empty()
        || requested_path
            .bytes()
            .any(|b| b == 0 || b == b'\n' || b == b'\r' || b.is_ascii_control())
    {
        return PolicyDecision::Deny {
            reason: "invalid_path_characters".to_string(),
        };
    }

    let req = Path::new(requested_path);
    if !req.is_absolute() {
        return PolicyDecision::Deny {
            reason: "relative_path_rejected".to_string(),
        };
    }
    for comp in req.components() {
        match comp {
            Component::ParentDir => {
                return PolicyDecision::Deny {
                    reason: "path_traversal_rejected".to_string(),
                };
            }
            Component::CurDir => {
                return PolicyDecision::Deny {
                    reason: "dot_component_rejected".to_string(),
                };
            }
            _ => {}
        }
    }

    // Check built-in and configured non-overridable hard_deny against requested path FIRST.
    if let Some(reason) = matches_builtin_hard_deny(req) {
        return PolicyDecision::HardDeny { reason };
    }
    if let Some(pat) = matches_any_pattern(&policy.hard_deny, requested_path) {
        return PolicyDecision::HardDeny {
            reason: format!("hard_deny_pattern:{pat}"),
        };
    }

    // Reject symlinks at the target itself before canonicalization.
    let target_lmeta = match fs::symlink_metadata(req) {
        Ok(m) => m,
        Err(e) => {
            return PolicyDecision::Deny {
                reason: format!("target_metadata_failed:{e}"),
            };
        }
    };
    if target_lmeta.file_type().is_symlink() {
        return PolicyDecision::Deny {
            reason: "symlink_target_rejected".to_string(),
        };
    }
    if !target_lmeta.file_type().is_file() {
        return PolicyDecision::Deny {
            reason: "non_regular_file_rejected".to_string(),
        };
    }
    if target_lmeta.nlink() != 1 {
        return PolicyDecision::Deny {
            reason: "hardlink_target_rejected".to_string(),
        };
    }

    let canonical_target = match fs::canonicalize(req) {
        Ok(p) => p,
        Err(e) => {
            return PolicyDecision::Deny {
                reason: format!("canonicalize_failed:{e}"),
            };
        }
    };
    let canon_str = match canonical_target.to_str() {
        Some(s) => s,
        None => {
            return PolicyDecision::Deny {
                reason: "non_utf8_canonical_path_rejected".to_string(),
            };
        }
    };

    // Re-check hard_deny against canonicalized target so symlinks/aliases cannot bypass it.
    if let Some(reason) = matches_builtin_hard_deny(&canonical_target) {
        return PolicyDecision::HardDeny { reason };
    }
    if let Some(pat) = matches_any_pattern(&policy.hard_deny, canon_str) {
        return PolicyDecision::HardDeny {
            reason: format!("hard_deny_pattern:{pat}"),
        };
    }

    // Check explicit read_deny against both raw and canonical paths.
    if let Some(pat) = matches_any_pattern(&policy.read_deny, requested_path)
        .or_else(|| matches_any_pattern(&policy.read_deny, canon_str))
    {
        return PolicyDecision::Deny {
            reason: format!("read_deny_pattern:{pat}"),
        };
    }

    // Check explicit read_ask against both raw and canonical paths.
    if let Some(pat) = matches_any_pattern(&policy.read_ask, requested_path)
        .or_else(|| matches_any_pattern(&policy.read_ask, canon_str))
    {
        return PolicyDecision::Ask {
            reason: format!("read_ask_pattern:{pat}"),
        };
    }

    // Match against explicitly allowlisted roots and reject any symlink component inside the root.
    for raw_root_str in &policy.read_allow {
        let raw_root = Path::new(raw_root_str);
        let Ok(canon_root) = fs::canonicalize(raw_root) else {
            continue;
        };
        if !canon_root.is_dir() {
            continue;
        }
        if canonical_target.starts_with(&canon_root) && canonical_target != canon_root {
            // Ensure requested path entered via this root directly and traversed ZERO symlinks below it.
            let suffix = if let Ok(rel) = req.strip_prefix(raw_root) {
                Some((raw_root, rel))
            } else if let Ok(rel) = req.strip_prefix(&canon_root) {
                Some((canon_root.as_path(), rel))
            } else {
                None
            };
            let Some((walk_base, rel)) = suffix else {
                return PolicyDecision::Deny {
                    reason: "symlink_ancestor_outside_root_rejected".to_string(),
                };
            };
            if has_symlink_component(walk_base, rel) {
                return PolicyDecision::Deny {
                    reason: "symlink_component_inside_root_rejected".to_string(),
                };
            }
            return PolicyDecision::Allow {
                canonical_path: canonical_target,
                matched_root: canon_root,
            };
        }
    }

    match policy.default_action {
        PolicyAction::Deny => PolicyDecision::Deny {
            reason: "not_in_read_allowlist".to_string(),
        },
        PolicyAction::Ask => PolicyDecision::Ask {
            reason: "default_action_ask".to_string(),
        },
        PolicyAction::Allow => PolicyDecision::Deny {
            reason: "invalid_default_allow_refused".to_string(),
        },
    }
}

fn has_symlink_component(base: &Path, rel: &Path) -> bool {
    let mut cur = base.to_path_buf();
    for comp in rel.components() {
        match comp {
            Component::Normal(seg) => {
                cur.push(seg);
                match fs::symlink_metadata(&cur) {
                    Ok(m) if m.file_type().is_symlink() => return true,
                    Ok(_) => {}
                    Err(_) => return true,
                }
            }
            _ => return true,
        }
    }
    false
}

fn matches_builtin_hard_deny(path: &Path) -> Option<String> {
    let raw = path.to_string_lossy();
    let lower_full = raw.to_ascii_lowercase();
    if lower_full == "/etc/shadow"
        || lower_full == "/etc/master.passwd"
        || lower_full.starts_with("/library/keychains/")
        || lower_full == "/library/keychains"
    {
        return Some(format!("builtin_hard_deny:{raw}"));
    }
    for comp in path.components() {
        if let Component::Normal(os) = comp {
            let s = os.to_string_lossy();
            let low = s.to_ascii_lowercase();
            if matches!(
                low.as_str(),
                ".ssh" | ".aws" | ".gnupg" | ".hermes" | ".netrc" | ".env" | "keychains"
            ) || low.starts_with(".env.")
            {
                return Some(format!("builtin_hard_deny_component:{s}"));
            }
        }
    }
    None
}

fn canonicalize_best_effort(path_str: &str) -> Option<String> {
    let p = Path::new(path_str);
    if !p.is_absolute() {
        return None;
    }
    if let Ok(canon) = fs::canonicalize(p) {
        return canon.to_str().map(|s| s.to_string());
    }
    // Walk up until an existing ancestor can be canonicalized, then re-append remaining suffix.
    let mut suffix: Vec<&std::ffi::OsStr> = Vec::new();
    let mut cur = p;
    while let Some(name) = cur.file_name() {
        suffix.push(name);
        let Some(parent) = cur.parent() else {
            break;
        };
        if let Ok(mut canon_parent) = fs::canonicalize(parent) {
            for seg in suffix.into_iter().rev() {
                canon_parent.push(seg);
            }
            return canon_parent.to_str().map(|s| s.to_string());
        }
        cur = parent;
    }
    None
}

fn canonicalize_pattern_prefix(pat: &str) -> Option<String> {
    if !pat.contains('*') {
        return canonicalize_best_effort(pat);
    }
    let p = Path::new(pat);
    if !p.is_absolute() {
        return None;
    }
    // Split absolute wildcard pattern at the first component containing '*', canonicalize
    // the static directory prefix, and re-append the wildcard suffix.
    let mut static_prefix = PathBuf::new();
    let mut wildcard_suffix: Vec<&std::ffi::OsStr> = Vec::new();
    let mut hit_wildcard = false;
    for comp in p.components() {
        if hit_wildcard {
            wildcard_suffix.push(comp.as_os_str());
        } else if comp.as_os_str().to_string_lossy().contains('*') {
            hit_wildcard = true;
            wildcard_suffix.push(comp.as_os_str());
        } else {
            static_prefix.push(comp.as_os_str());
        }
    }
    let prefix_str = static_prefix.to_str()?;
    let canon_prefix = canonicalize_best_effort(prefix_str)?;
    let mut out = PathBuf::from(canon_prefix);
    for seg in wildcard_suffix {
        out.push(seg);
    }
    out.to_str().map(|s| s.to_string())
}

fn matches_any_pattern<'a>(patterns: &'a [String], path_str: &str) -> Option<&'a str> {
    let path_norm = normalize_case(path_str);
    let file_name = Path::new(path_str)
        .file_name()
        .and_then(|s| s.to_str())
        .map(normalize_case);
    for pat in patterns {
        let mut candidates = vec![pat.clone()];
        if let Some(canon_pat) = canonicalize_pattern_prefix(pat) {
            if canon_pat != *pat {
                candidates.push(canon_pat);
            }
        }
        for cand in &candidates {
            let pat_norm = normalize_case(cand);
            if pat_norm.contains('*') {
                if glob_match(&pat_norm, &path_norm) {
                    return Some(pat.as_str());
                }
                if !pat_norm.contains('/') {
                    if let Some(ref fname) = file_name {
                        if glob_match(&pat_norm, fname) {
                            return Some(pat.as_str());
                        }
                    }
                }
            } else {
                let pat_path = Path::new(&pat_norm);
                let target_path = Path::new(&path_norm);
                if target_path == pat_path || target_path.starts_with(pat_path) {
                    return Some(pat.as_str());
                }
                if !pat_norm.contains('/') {
                    if let Some(ref fname) = file_name {
                        if fname == &pat_norm {
                            return Some(pat.as_str());
                        }
                    }
                }
            }
        }
    }
    None
}

fn normalize_case(s: &str) -> String {
    #[cfg(target_os = "macos")]
    {
        s.to_lowercase()
    }
    #[cfg(not(target_os = "macos"))]
    {
        s.to_string()
    }
}

/// Deterministic wildcard matcher supporting `*` (matches any sequence of bytes).
fn glob_match(pattern: &str, text: &str) -> bool {
    let p = pattern.as_bytes();
    let t = text.as_bytes();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_idx: Option<usize> = None;
    let mut match_idx = 0usize;

    while ti < t.len() {
        if pi < p.len() && p[pi] == t[ti] {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == b'*' {
            star_idx = Some(pi);
            match_idx = ti;
            pi += 1;
        } else if let Some(si) = star_idx {
            pi = si + 1;
            match_idx += 1;
            ti = match_idx;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == b'*' {
        pi += 1;
    }
    pi == p.len()
}
