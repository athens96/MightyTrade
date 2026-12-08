//! Scoped API tokens for MightyTrade MCP server (MT-39).
//!
//! Raw tokens (`mt_mcp_<48 hex>`) are returned ONCE at creation time and stored solely
//! as SHA-256 hashes so database compromise cannot reveal reusable credentials.

use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use uuid::Uuid;

use crate::errors::{ApiError, ApiResult};
use crate::state::AppState;
use crate::users::repository::{get_user, now_iso, status_of};

pub const MCP_TOKENS: &str = "mcp_tokens";
pub const VALID_SCOPES: [&str; 3] = ["read", "paper", "semi_propose"];
const LAST_USED_WRITE_INTERVAL_SECS: i64 = 60;

#[derive(Debug, Clone)]
pub struct VerifiedMcpToken {
    pub token_id: String,
    pub user_id: String,
    pub label: String,
    pub scopes: Vec<String>,
}

impl VerifiedMcpToken {
    pub fn has_scope(&self, scope: &str) -> bool {
        self.scopes.iter().any(|s| s == scope)
    }
}

fn sha256_hex(raw: &str) -> String {
    let digest = Sha256::digest(raw.as_bytes());
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn parse_scopes(raw: Option<&Value>) -> ApiResult<Vec<String>> {
    let mut scopes: Vec<String> = match raw.and_then(|v| v.as_array()) {
        Some(arr) => arr
            .iter()
            .filter_map(|v| v.as_str().map(|s| s.trim().to_lowercase()))
            .filter(|s| !s.is_empty())
            .collect(),
        None => vec!["read".to_string()],
    };
    if scopes.is_empty() {
        scopes.push("read".to_string());
    }
    for s in &scopes {
        if s == "live" || s == "trade" || s == "admin" {
            return Err(ApiError::forbidden(
                "live_scope_forbidden",
                "보안 원칙상 MCP 토큰에는 무인 실거래 직접 주문 권한을 부여할 수 없습니다 (read / paper / semi_propose 만 허용)",
            ));
        }
        if !VALID_SCOPES.contains(&s.as_str()) {
            return Err(ApiError::bad_request(
                "invalid_scope",
                format!("지원하지 않는 권한 스코프입니다: {s} (허용: read, paper, semi_propose)"),
            ));
        }
    }
    // Always include "read" so paper/semi_propose tokens can inspect state
    if !scopes.iter().any(|s| s == "read") {
        scopes.insert(0, "read".to_string());
    }
    scopes.sort();
    scopes.dedup();
    Ok(scopes)
}

pub fn create_token(
    state: &AppState,
    user_id: &str,
    label: &str,
    raw_scopes: Option<&Value>,
) -> ApiResult<Value> {
    let clean_label = label.trim();
    if clean_label.is_empty() || clean_label.chars().count() > 60 {
        return Err(ApiError::bad_request(
            "invalid_label",
            "토큰 이름은 1~60자 이내로 입력하세요",
        ));
    }
    let scopes = parse_scopes(raw_scopes)?;
    let existing = list_tokens(state, user_id);
    if existing.len() >= 20 {
        return Err(ApiError::conflict(
            "token_limit_reached",
            "MCP 토큰은 사용자당 최대 20개까지 발급할 수 있습니다",
        ));
    }

    let token_id = Uuid::new_v4().to_string();
    let entropy = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
    let raw_token = format!("mt_mcp_{}", &entropy[..48]);
    let hash = sha256_hex(&raw_token);
    let prefix = format!("{}…", &raw_token[..14]);
    let now = now_iso();

    let rec = json!({
        "id": token_id,
        "user_id": user_id,
        "label": clean_label,
        "prefix": prefix,
        "token_hash": hash,
        "scopes": scopes,
        "revoked": false,
        "created_at": now,
        "last_used_at": Value::Null,
    });
    state.store.put(MCP_TOKENS, &token_id, rec.clone());

    Ok(json!({
        "token": raw_token,
        "item": public_view(&rec),
    }))
}

pub fn public_view(rec: &Value) -> Value {
    json!({
        "id": rec["id"],
        "label": rec["label"],
        "prefix": rec["prefix"],
        "scopes": rec["scopes"],
        "created_at": rec["created_at"],
        "last_used_at": rec["last_used_at"],
    })
}

pub fn list_tokens(state: &AppState, user_id: &str) -> Vec<Value> {
    let mut items: Vec<Value> = state
        .store
        .find_all(MCP_TOKENS)
        .into_iter()
        .filter(|r| {
            r.get("user_id").and_then(|v| v.as_str()) == Some(user_id)
                && !r.get("revoked").and_then(|v| v.as_bool()).unwrap_or(false)
        })
        .collect();
    items.sort_by(|a, b| {
        b["created_at"]
            .as_str()
            .unwrap_or("")
            .cmp(a["created_at"].as_str().unwrap_or(""))
    });
    items.iter().map(public_view).collect()
}

pub fn revoke_token(state: &AppState, user_id: &str, token_id: &str) -> ApiResult<()> {
    let Some(mut rec) = state.store.get(MCP_TOKENS, token_id) else {
        return Err(ApiError::not_found("token_not_found", "토큰을 찾을 수 없습니다"));
    };
    if rec.get("user_id").and_then(|v| v.as_str()) != Some(user_id) {
        return Err(ApiError::not_found("token_not_found", "토큰을 찾을 수 없습니다"));
    }
    rec["revoked"] = json!(true);
    rec["revoked_at"] = json!(now_iso());
    state.store.put(MCP_TOKENS, token_id, rec);
    Ok(())
}

pub fn authenticate_bearer(state: &AppState, bearer: Option<&str>) -> ApiResult<VerifiedMcpToken> {
    let raw = bearer
        .and_then(|h| h.strip_prefix("Bearer ").or_else(|| h.strip_prefix("bearer ")))
        .map(str::trim)
        .filter(|s| s.starts_with("mt_mcp_") && s.len() >= 24)
        .ok_or_else(|| {
            ApiError::unauthorized(
                "mcp_auth_required",
                "Authorization: Bearer mt_mcp_... 헤더가 필요합니다",
            )
        })?;
    let hash = sha256_hex(raw);
    let hash_bytes = hash.as_bytes();

    // Constant-time hash scan across all active tokens to prevent timing side-channels
    let mut matched: Option<Value> = None;
    for rec in state.store.find_all(MCP_TOKENS) {
        if rec.get("revoked").and_then(|v| v.as_bool()).unwrap_or(false) {
            continue;
        }
        if let Some(stored) = rec.get("token_hash").and_then(|v| v.as_str()) {
            let sb = stored.as_bytes();
            if sb.len() == hash_bytes.len() && bool::from(sb.ct_eq(hash_bytes)) {
                matched = Some(rec);
            }
        }
    }
    let matched = matched.ok_or_else(|| {
        ApiError::unauthorized("invalid_mcp_token", "유효하지 않거나 폐기된 MCP 토큰입니다")
    })?;

    let uid = matched["user_id"].as_str().unwrap_or("").to_string();
    let user = get_user(state, &uid).ok_or_else(|| {
        ApiError::unauthorized("user_not_found", "토큰 소유 계정을 찾을 수 없습니다")
    })?;
    if status_of(&user) != "approved" {
        return Err(ApiError::forbidden(
            "user_not_approved",
            "승인되지 않았거나 비활성화된 계정입니다",
        ));
    }

    let token_id = matched["id"].as_str().unwrap_or("").to_string();
    // Throttle `last_used_at` SQLite writes to at most once per 60s per token to avoid
    // write-lock contention during bursty read-only MCP tool calls.
    let now_dt = Utc::now();
    let should_update_last_used = matched
        .get("last_used_at")
        .and_then(|v| v.as_str())
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .is_none_or(|prev| (now_dt - prev.with_timezone(&Utc)).num_seconds() >= LAST_USED_WRITE_INTERVAL_SECS);
    if should_update_last_used {
        let mut updated = matched.clone();
        updated["last_used_at"] = json!(now_dt.to_rfc3339());
        state.store.put(MCP_TOKENS, &token_id, updated);
    }

    let scopes = matched["scopes"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();

    Ok(VerifiedMcpToken {
        token_id,
        user_id: uid,
        label: matched["label"].as_str().unwrap_or("").to_string(),
        scopes,
    })
}
