//! Bidirectional Telegram remote control webhook handler (Freqtrade-inspired, MT-38).
//!
//! Security invariants:
//! - Requires user to opt in (`telegram_remote_enabled == true`).
//! - Verifies `X-Telegram-Bot-Api-Secret-Token` in constant time against per-user encrypted secret.
//! - Strictly checks incoming `chat.id` matches the user's whitelisted `telegram_chat_id`.
//! - Live order approval (`/approve <OTP> [bot]`) ALWAYS verifies 6-digit TOTP via `auth::otp::verify`.

use serde_json::{json, Value};
use subtle::ConstantTimeEq;

use crate::auth::otp;
use crate::autotrade::{analytics, bots, executor, semi};
use crate::errors::{ApiError, ApiResult};
use crate::state::AppState;
use crate::users::{credentials, repository as users};

fn ct_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    ab.len() == bb.len() && bool::from(ab.ct_eq(bb))
}

fn extract_chat_and_text(update: &Value) -> Option<(String, String)> {
    let msg = update
        .get("message")
        .or_else(|| update.get("edited_message"))?;
    let chat_id_val = msg.pointer("/chat/id")?;
    let chat_id = if let Some(n) = chat_id_val.as_i64() {
        n.to_string()
    } else if let Some(s) = chat_id_val.as_str() {
        s.trim().to_string()
    } else {
        return None;
    };
    let text = msg.get("text").and_then(|v| v.as_str())?.trim().to_string();
    if text.is_empty() {
        return None;
    }
    Some((chat_id, text))
}

fn parse_command(raw: &str) -> (String, Vec<String>) {
    let mut parts = raw.split_whitespace();
    let first = parts.next().unwrap_or("");
    // Strip optional @BotUsername suffix (e.g. "/status@MightyTradeBot" -> "/status")
    let cmd = first
        .split('@')
        .next()
        .unwrap_or("")
        .to_lowercase();
    let args: Vec<String> = parts.map(|s| s.to_string()).collect();
    (cmd, args)
}

fn format_status_reply(state: &AppState, user: &Value, uid: &str) -> String {
    let halted = user
        .get("autotrade_halted")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let list = bots::list_for(state, uid);
    let mut lines = vec![format!(
        "🤖 [Mighty Trade 봇 가동 현황] (비상중지: {})",
        if halted { "🛑 중지됨" } else { "🟢 정상" }
    )];
    if list.is_empty() {
        lines.push("등록된 자동매매 봇이 없습니다.".to_string());
        return lines.join("\n");
    }
    let mut active_cnt = 0usize;
    for b in &list {
        let on = b["enabled"].as_bool().unwrap_or(false);
        if on {
            active_cnt += 1;
        }
        let mode = b["mode"].as_str().unwrap_or("paper");
        let mode_lbl = match mode {
            "live" => "실거래",
            "semi" => "반자동",
            _ => "모의",
        };
        let name = b["name"].as_str().unwrap_or("");
        let mkt = b["market"].as_str().unwrap_or("");
        let st_icon = if on { "▶" } else { "⏸" };
        let has_appr = semi::active_proposal(&b["state"][bots::state_key(mode)], None).is_some();
        let appr_tag = if has_appr { " [✋승인대기]" } else { "" };
        lines.push(format!("{st_icon} [{mode_lbl}·{mkt}] {name}{appr_tag}"));
    }
    lines.push(format!("총 {}개 중 {}개 가동 중", list.len(), active_cnt));
    lines.join("\n")
}

fn format_profit_reply(state: &AppState, uid: &str) -> String {
    let ov = analytics::build_overview(state, uid);
    let fmt_group = |title: &str, grp: &Value| -> String {
        let count = grp["count"].as_u64().unwrap_or(0);
        if count == 0 {
            return format!("{title}: 운용 중인 봇 없음");
        }
        let kr = &grp["KR"];
        let us = &grp["US"];
        let mut parts = vec![format!("{title} ({count}개):")];
        if kr["count"].as_u64().unwrap_or(0) > 0 {
            let pnl = kr["pnl"].as_f64().unwrap_or(0.0);
            let pct = kr["return_pct"].as_f64().unwrap_or(0.0);
            parts.push(format!("  • KR: {pnl:+.0}원 ({pct:+.2}%)"));
        }
        if us["count"].as_u64().unwrap_or(0) > 0 {
            let pnl = us["pnl"].as_f64().unwrap_or(0.0);
            let pct = us["return_pct"].as_f64().unwrap_or(0.0);
            parts.push(format!("  • US: {pnl:+.2} USD ({pct:+.2}%)"));
        }
        parts.join("\n")
    };
    let real_str = fmt_group("💰 실제 투자(실거래·반자동)", &ov["groups"]["real"]);
    let virt_str = fmt_group("🧪 가상 투자(모의)", &ov["groups"]["virtual"]);
    format!("📊 [Mighty Trade 수익 요약]\n{real_str}\n{virt_str}")
}

async fn handle_pause(state: &AppState, uid: &str, query: &str) -> String {
    let q = query.trim();
    if q.is_empty() {
        return "사용법: /pause <봇 이름 또는 ID>\n예) /pause 삼성전자".to_string();
    }
    let q_low = q.to_lowercase();
    let list = bots::list_for(state, uid);
    let matched: Vec<Value> = list
        .into_iter()
        .filter(|b| {
            let id = b["id"].as_str().unwrap_or("").to_lowercase();
            let name = b["name"].as_str().unwrap_or("").to_lowercase();
            id == q_low || id.starts_with(&q_low) || name.contains(&q_low)
        })
        .collect();

    if matched.is_empty() {
        return format!("'{q}'에 해당하는 봇을 찾지 못했습니다. /status 로 이름을 확인해 주세요.");
    }
    if matched.len() > 1 {
        let names: Vec<String> = matched
            .iter()
            .map(|b| format!("• {} ({})", b["name"].as_str().unwrap_or(""), &b["id"].as_str().unwrap_or("")[..8.min(b["id"].as_str().unwrap_or("").len())]))
            .collect();
        return format!("여러 봇이 일치합니다. 더 구체적인 이름이나 ID를 입력해 주세요:\n{}", names.join("\n"));
    }

    let mut bot = matched.into_iter().next().unwrap();
    let name = bot["name"].as_str().unwrap_or("").to_string();
    bot["enabled"] = json!(false);
    bots::log(
        state,
        &bot,
        "halt",
        "텔레그램 원격 명령(/pause)으로 일시정지되었습니다",
        "warn",
        None,
    )
    .await;
    bots::save(state, &mut bot);
    format!("⏸ [{name}] 봇을 일시정지했습니다.")
}

async fn handle_stop_all(state: &AppState, uid: &str) -> String {
    let _ = users::update_user(state, uid, json!({ "autotrade_halted": true }));
    let mut cancelled = 0usize;
    let mut paused = 0usize;
    for mut bot in bots::list_for(state, uid) {
        if bot["enabled"].as_bool().unwrap_or(false) {
            bot["enabled"] = json!(false);
            paused += 1;
        }
        let has_pend = bot["state"]["live"]["pending"]
            .as_array()
            .is_some_and(|a| !a.is_empty());
        if has_pend {
            if let Ok(n) = executor::cancel_live_pending(state, &bot).await {
                cancelled += n;
            }
        }
        bots::log(
            state,
            &bot,
            "halt",
            "텔레그램 비상 명령(/stop_all)으로 전체 중지되었습니다",
            "warn",
            None,
        )
        .await;
        bots::save(state, &mut bot);
    }
    format!(
        "🛑 비상 전체 중지 완료!\n• 자동매매 글로벌 잠금: 활성화\n• 정지된 봇: {paused}개\n• 취소된 실거래 대기 주문: {cancelled}건\n재개는 웹 앱에서 OTP 인증 후 가능합니다."
    )
}

async fn handle_approve(state: &AppState, user: &Value, uid: &str, args: &[String]) -> String {
    if user
        .get("autotrade_halted")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        return "🛑 비상 전체 중지(글로벌 잠금) 상태에서는 주문 승인이 차단됩니다. 웹 앱에서 OTP로 비상 중지를 해제한 뒤 다시 시도해 주세요.".to_string();
    }
    let Some(otp_code) = args.first().map(|s| s.trim()) else {
        return "사용법: /approve <OTP 6자리> [봇ID]\n보안을 위해 승인 시 반드시 6자리 OTP가 필요합니다.".to_string();
    };
    if otp_code.len() != 6 || !otp_code.bytes().all(|b| b.is_ascii_digit()) {
        return "⚠️ OTP는 숫자 6자리여야 합니다. 예) /approve 123456".to_string();
    }
    if let Err(e) = otp::verify(state, user, otp_code) {
        return format!("🔒 OTP 인증 실패: {}", e.message);
    }

    let target_filter = args.get(1).map(|s| s.trim().to_lowercase());
    let pending_bots: Vec<Value> = bots::list_for(state, uid)
        .into_iter()
        .filter(|b| {
            let mode = b["mode"].as_str().unwrap_or("paper");
            if mode != "semi" {
                return false;
            }
            if semi::active_proposal(&b["state"]["live"], None).is_none() {
                return false;
            }
            if let Some(ref tf) = target_filter {
                let id = b["id"].as_str().unwrap_or("").to_lowercase();
                let name = b["name"].as_str().unwrap_or("").to_lowercase();
                id == *tf || id.starts_with(tf) || name.contains(tf)
            } else {
                true
            }
        })
        .collect();

    if pending_bots.is_empty() {
        return "현재 승인 대기 중인 반자동 주문 제안이 없습니다.".to_string();
    }
    if pending_bots.len() > 1 {
        let names: Vec<String> = pending_bots
            .iter()
            .map(|b| {
                let id = b["id"].as_str().unwrap_or("");
                format!("• {} (ID: {})", b["name"].as_str().unwrap_or(""), &id[..8.min(id.len())])
            })
            .collect();
        return format!(
            "승인 대기 봇이 {}개입니다. 봇 ID를 함께 입력해 주세요:\n{}\n예) /approve <새 OTP 6자리> <봇ID>",
            pending_bots.len(),
            names.join("\n")
        );
    }

    let mut bot = pending_bots.into_iter().next().unwrap();
    let name = bot["name"].as_str().unwrap_or("").to_string();
    match semi::approve_proposal(state, &mut bot, None).await {
        Ok(res) => {
            let sent = res.get("sent").and_then(|v| v.as_u64()).unwrap_or(0);
            format!("✅ [{name}] 1클릭 승인 완료 — 주문 {sent}건이 전송되었습니다.")
        }
        Err(e) => format!("⚠️ [{name}] 승인 주문 전송 실패: {}", e.message),
    }
}

pub fn verify_webhook_access(
    state: &AppState,
    user_id: &str,
    secret_header: Option<&str>,
) -> ApiResult<(Value, credentials::NotificationConfig)> {
    let invalid_secret = || {
        ApiError::unauthorized(
            "invalid_telegram_secret",
            "텔레그램 웹훅 비밀 토큰이 일치하지 않거나 원격 제어가 비활성화되어 있습니다",
        )
    };
    let user = users::get_user(state, user_id).ok_or_else(invalid_secret)?;
    let cfg = credentials::get_notifications(state, user_id).ok_or_else(invalid_secret)?;
    let expected_secret = cfg.telegram_webhook_secret.as_deref().unwrap_or("");
    let provided = secret_header.unwrap_or("").trim();
    if !cfg.telegram_remote_enabled
        || expected_secret.is_empty()
        || provided.is_empty()
        || !ct_eq(expected_secret, provided)
    {
        return Err(invalid_secret());
    }
    if users::status_of(&user) != "approved" {
        return Err(ApiError::forbidden(
            "user_not_approved",
            "승인되지 않았거나 정지된 계정은 원격 제어를 사용할 수 없습니다",
        ));
    }
    Ok((user, cfg))
}

pub async fn handle_webhook(
    state: &AppState,
    user_id: &str,
    secret_header: Option<&str>,
    update: &Value,
) -> ApiResult<Value> {
    let (user, cfg) = verify_webhook_access(state, user_id, secret_header)?;

    let Some((chat_id, text)) = extract_chat_and_text(update) else {
        return Ok(json!({ "ok": true, "ignored": "no_text_message" }));
    };

    // Strict chat_id whitelist enforcement
    if !ct_eq(cfg.telegram_chat_id.trim(), chat_id.trim()) {
        tracing::warn!(
            "telegram remote rejected unauthorized chat_id={} for user={}",
            chat_id,
            &user_id[..user_id.len().min(8)]
        );
        return Err(ApiError::forbidden(
            "unauthorized_chat_id",
            "등록되지 않은 Telegram Chat ID 입니다",
        ));
    }

    let (cmd, args) = parse_command(&text);
    let reply = match cmd.as_str() {
        "/status" => format_status_reply(state, &user, user_id),
        "/profit" => format_profit_reply(state, user_id),
        "/pause" => handle_pause(state, user_id, &args.join(" ")).await,
        "/stop_all" => handle_stop_all(state, user_id).await,
        "/approve" => handle_approve(state, &user, user_id, &args).await,
        "/help" | "/start" => [
            "🤖 Mighty Trade 원격 제어 명령어",
            "• /status — 전체 봇 가동 현황 조회",
            "• /profit — 실제 투자 vs 가상 투자 수익 분리 조회",
            "• /pause <봇이름> — 특정 봇 일시정지",
            "• /stop_all — 비상 전체 중지 (미체결 취소 + 잠금)",
            "• /approve <OTP 6자리> [봇ID] — 반자동 주문 승인",
        ]
        .join("\n"),
        _ => format!("알 수 없는 명령어입니다: {cmd}\n/help 로 지원 명령어를 확인해 주세요."),
    };

    let mut delivered = false;
    if let Some(ref tok) = cfg.telegram_bot_token {
        let tg_url = format!("https://api.telegram.org/bot{tok}/sendMessage");
        let payload = json!({ "chat_id": cfg.telegram_chat_id, "text": reply });
        delivered = state.notifier_hook.send_http(&tg_url, &payload).await.is_ok();
    }

    Ok(json!({
        "ok": true,
        "command": cmd,
        "reply": reply,
        "delivered": delivered,
    }))
}
