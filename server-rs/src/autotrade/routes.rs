//! Auto-trading API: bots, paper/semi/live mode, kill switch, analytics, webhook receiver.

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::Utc;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::extractors::AuthUser;
use crate::auth::otp;
use crate::autotrade::{
    analytics, bots, entry_timing, executor, exposure, extractors, multi_daytrade, protections,
    scalp, scheduler, semi, telegram, webhook,
};
use crate::errors::{ApiError, ApiResult};
use crate::market::models::Market;
use crate::state::AppState;
use crate::trading::orders as trading;
use crate::users::{credentials, repository as users};

/// Tight body size cap (64 KiB) for unauthenticated inbound webhook endpoints (`MT-54`).
const WEBHOOK_MAX_BODY_BYTES: usize = 64 * 1024;

pub fn router() -> Router<AppState> {
    let webhook_routes = Router::new()
        .route("/webhook/{bot_id}", post(inbound_webhook))
        .route("/telegram/webhook/{user_id}", post(inbound_telegram_webhook))
        .layer(DefaultBodyLimit::max(WEBHOOK_MAX_BODY_BYTES));

    Router::new()
        .route("/status", get(status))
        .route("/halt", post(halt))
        .route("/resume", post(resume))
        .route("/overview", get(overview))
        .route("/exposure-guard", get(get_exposure_guard).put(update_exposure_guard))
        .route("/extractors", get(list_extractors))
        .route("/extractors/preview", post(preview_extractor))
        .route("/bots", get(list_bots).post(create_bot))
        .route("/bots/{bot_id}", get(get_bot).put(update_bot).delete(delete_bot))
        .route("/bots/{bot_id}/tearsheet", get(get_bot_tearsheet))
        .route("/bots/{bot_id}/entry-comparison", get(get_entry_comparison))
        .route("/bots/{bot_id}/enable", post(enable_bot))
        .route("/bots/{bot_id}/disable", post(disable_bot))
        .route("/bots/{bot_id}/mode", post(set_mode))
        .route("/bots/{bot_id}/approve", post(approve_bot_order))
        .route("/bots/{bot_id}/skip", post(skip_bot_order))
        .route("/bots/{bot_id}/evaluate", post(evaluate_bot))
        .route("/bots/{bot_id}/refresh-candidates", post(refresh_bot_candidates))
        .route("/bots/{bot_id}/run", post(run_bot_now))
        .route("/bots/{bot_id}/webhook-secret", post(manage_webhook_secret))
        .route("/bots/{bot_id}/reset", post(reset_bot))
        .merge(webhook_routes)
}

fn fresh_user(state: &AppState, fallback: &Value) -> Value {
    let uid = fallback["id"].as_str().unwrap_or("");
    users::get_user(state, uid).unwrap_or_else(|| fallback.clone())
}

fn need_toss(state: &AppState, uid: &str) -> ApiResult<()> {
    if !credentials::has_active_broker(state, uid) {
        return Err(ApiError::conflict(
            "toss_credentials_required",
            "증권사 API 키(토스증권 또는 키움증권)를 먼저 등록하세요 (설정)",
        ));
    }
    Ok(())
}

async fn status(State(state): State<AppState>, AuthUser(user): AuthUser) -> Json<Value> {
    let u = fresh_user(&state, &user);
    Json(json!({
        "halted": u.get("autotrade_halted").and_then(|v| v.as_bool()).unwrap_or(false),
        "scheduler": state.scheduler.status_json(),
    }))
}

async fn halt(State(state): State<AppState>, AuthUser(user): AuthUser) -> ApiResult<Json<Value>> {
    let uid = user["id"].as_str().unwrap_or("");
    let _ = users::update_user(&state, uid, json!({ "autotrade_halted": true }))?;
    let mut cancelled = 0usize;
    for mut bot in bots::list_for(&state, uid) {
        let has_pend = bot["state"]["live"]["pending"]
            .as_array()
            .is_some_and(|a| !a.is_empty());
        if has_pend {
            match executor::cancel_live_pending(&state, &bot).await {
                Ok(n) => cancelled += n,
                Err(e) => {
                    bots::log(
                        &state,
                        &bot,
                        "error",
                        &format!("전체 중지 중 취소 실패: {}", e.message),
                        "error",
                        None,
                    )
                    .await;
                }
            }
        }
        bots::log(
            &state,
            &bot,
            "halt",
            "전체 중지 — 자동매매가 멈췄습니다",
            "warn",
            None,
        )
        .await;
        let _ = &mut bot;
    }
    Ok(Json(json!({ "halted": true, "cancelled": cancelled })))
}

async fn resume(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    body: Option<Json<Value>>,
) -> ApiResult<Json<Value>> {
    let body = body.map(|Json(v)| v).unwrap_or_else(|| json!({}));
    let u = fresh_user(&state, &user);
    let code = body.get("otp_code").and_then(|v| v.as_str()).unwrap_or("");
    otp::verify(&state, &u, code)?;
    let uid = u["id"].as_str().unwrap_or("");
    let _ = users::update_user(&state, uid, json!({ "autotrade_halted": false }))?;
    Ok(Json(json!({ "halted": false })))
}

async fn overview(State(state): State<AppState>, AuthUser(user): AuthUser) -> Json<Value> {
    let uid = user["id"].as_str().unwrap_or("");
    Json(analytics::build_overview_async(&state, uid).await)
}

async fn get_exposure_guard(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
) -> Json<Value> {
    let uid = user["id"].as_str().unwrap_or("");
    let user_bots = bots::list_for(&state, uid);
    Json(exposure::build_exposure_overview(&state, uid, &user_bots))
}

async fn update_exposure_guard(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    body: Option<Json<Value>>,
) -> ApiResult<Json<Value>> {
    let uid = user["id"].as_str().unwrap_or("");
    let body = body.map(|Json(v)| v).unwrap_or_else(|| json!({}));
    let cfg = exposure::ExposureGuardConfig::from_value(&body)?;
    exposure::save_config(&state, uid, &cfg)?;
    let user_bots = bots::list_for(&state, uid);
    Ok(Json(exposure::build_exposure_overview(&state, uid, &user_bots)))
}

async fn list_extractors(AuthUser(_user): AuthUser) -> Json<Value> {
    Json(extractors::metadata_json())
}

async fn preview_extractor(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    body: Option<Json<Value>>,
) -> ApiResult<Json<Value>> {
    let uid = user["id"].as_str().unwrap_or("");
    let body = body.map(|Json(v)| v).unwrap_or_else(|| json!({}));
    let market = Market::parse(body.get("market").and_then(|v| v.as_str()).unwrap_or("KR"))?;
    let extractor = body
        .get("extractor")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("volume_surge")
        .to_string();
    let universe = body
        .get("universe")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    let condition_seq = body
        .get("condition_seq")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    let custom_symbols: Vec<String> = match body.get("custom_symbols") {
        Some(Value::String(s)) => s
            .split(|c: char| c.is_whitespace() || c == ',' || c == ';')
            .map(|x| x.trim().to_uppercase())
            .filter(|x| !x.is_empty())
            .collect(),
        Some(Value::Array(arr)) => arr
            .iter()
            .filter_map(|v| v.as_str())
            .map(|x| x.trim().to_uppercase())
            .filter(|x| !x.is_empty())
            .collect(),
        _ => vec![],
    };
    let limit = body
        .get("limit")
        .and_then(|v| v.as_u64())
        .unwrap_or(8)
        .clamp(1, 20) as usize;

    let req = extractors::ExtractRequest {
        market,
        extractor: extractor.clone(),
        universe: universe.clone(),
        custom_symbols,
        condition_seq,
        limit,
        force_refresh: true,
    };
    let items = extractors::extract_candidates(&state, uid, &req).await?;
    let meta = extractors::get_extractor(&extractor);
    Ok(Json(json!({
        "market": market.as_str(),
        "extractor": extractor,
        "extractor_name": meta.map(|m| m.name).unwrap_or(&extractor),
        "universe": universe.unwrap_or_else(|| extractors::default_universe(market.as_str()).to_string()),
        "count": items.len(),
        "items": items.iter().map(|i| i.to_json()).collect::<Vec<_>>(),
    })))
}

async fn list_bots(State(state): State<AppState>, AuthUser(user): AuthUser) -> Json<Value> {
    let uid = user["id"].as_str().unwrap_or("");
    let raw_bots = bots::list_for(&state, uid);
    let resolved = analytics::resolve_names_for_bots(&state, uid, &raw_bots).await;
    let items: Vec<Value> = raw_bots
        .iter()
        .map(|b| {
            let mut pb = bots::public(b);
            analytics::enrich_public_bot_names(&mut pb, b, &resolved);
            pb
        })
        .collect();
    Json(json!({ "items": items }))
}

async fn create_bot(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    body: Option<Json<Value>>,
) -> ApiResult<Json<Value>> {
    let uid = user["id"].as_str().unwrap_or("");
    let body = body.map(|Json(v)| v).unwrap_or_else(|| json!({}));
    let mut rec = bots::create(&state, uid, &body)?;
    if executor::is_multi_daytrade(&rec) {
        multi_daytrade::initialize_candidates(&state, &mut rec).await;
    }
    let resolved = analytics::resolve_names_for_bots(&state, uid, std::slice::from_ref(&rec)).await;
    let mut pb = bots::public(&rec);
    analytics::enrich_public_bot_names(&mut pb, &rec, &resolved);
    Ok(Json(json!({ "bot": pb })))
}

#[derive(Deserialize)]
struct EventsQuery {
    limit: Option<usize>,
}

async fn get_bot(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Path(bot_id): Path<String>,
    Query(q): Query<EventsQuery>,
) -> ApiResult<Json<Value>> {
    let uid = user["id"].as_str().unwrap_or("");
    let bot = bots::get(&state, uid, &bot_id)?;
    let evs = bots::events(&state, &bot, q.limit.unwrap_or(100));
    let resolved = analytics::resolve_names_for_bots(&state, uid, std::slice::from_ref(&bot)).await;
    let mut pb = bots::public(&bot);
    analytics::enrich_public_bot_names(&mut pb, &bot, &resolved);
    Ok(Json(json!({ "bot": pb, "events": evs })))
}

async fn get_entry_comparison(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Path(bot_id): Path<String>,
) -> ApiResult<Json<Value>> {
    let bot = bots::get(&state, user["id"].as_str().unwrap_or(""), &bot_id)?;
    Ok(Json(entry_timing::report(
        &state,
        &bot,
        Utc::now().timestamp(),
    )?))
}

#[derive(Deserialize)]
struct TearsheetQuery {
    funding: Option<String>,
}

async fn get_bot_tearsheet(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Path(bot_id): Path<String>,
    Query(q): Query<TearsheetQuery>,
) -> ApiResult<Json<Value>> {
    let uid = user["id"].as_str().unwrap_or("");
    let bot = bots::get(&state, uid, &bot_id)?;
    let bot_mode = bot["mode"].as_str().unwrap_or("paper");
    let ledger_key = match q.funding.as_deref().unwrap_or("active") {
        "real" | "live" => "live",
        "virtual" | "paper" => "paper",
        _ => if bot_mode == "paper" { "paper" } else { "live" },
    };
    let st = &bot["state"][ledger_key];
    let mut rows: Vec<(i64, usize, f64)> = Vec::new();
    if let Some(arr) = st.get("equity").and_then(|v| v.as_array()) {
        for (idx, p) in arr.iter().enumerate() {
            let t = p.get("time").and_then(|v| v.as_i64()).or_else(|| {
                p.get("date")
                    .and_then(|v| v.as_str())
                    .and_then(|d| chrono::NaiveDate::parse_from_str(d.get(..10).unwrap_or(d), "%Y-%m-%d").ok())
                    .and_then(|nd| nd.and_hms_opt(0, 0, 0))
                    .map(|dt| dt.and_utc().timestamp())
            });
            let val = p
                .get("equity")
                .or_else(|| p.get("value"))
                .and_then(|v| v.as_f64())
                .filter(|x| x.is_finite() && *x > 0.0);
            if let (Some(ts), Some(ev)) = (t, val) {
                rows.push((ts, idx, ev));
            }
        }
    }
    rows.sort_by_key(|r| (r.0, r.1));
    let mut times = Vec::with_capacity(rows.len());
    let mut eq = Vec::with_capacity(rows.len());
    for (ts, _idx, ev) in rows {
        if times.last().copied() == Some(ts) {
            if let Some(last_eq) = eq.last_mut() {
                *last_eq = ev;
            }
        } else {
            times.push(ts);
            eq.push(ev);
        }
    }
    let trades_norm: Vec<Value> = st
        .get("trades")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .map(|t| {
                    let mut obj = t.as_object().cloned().unwrap_or_default();
                    if !obj.contains_key("open") {
                        let is_open = obj.get("exit_date").is_none_or(|v| v.is_null());
                        obj.insert("open".to_string(), json!(is_open));
                    }
                    Value::Object(obj)
                })
                .collect()
        })
        .unwrap_or_default();
    let ts = if times.len() >= 2 {
        crate::quant::metrics::build_tearsheet(&times, &eq, None, Some(&trades_norm))
    } else {
        json!({
            "metrics": {},
            "monthly_returns": { "years": [], "best_month": null, "worst_month": null, "positive_months": 0, "total_months": 0 },
            "top_drawdowns": [],
            "rolling": { "window": 0, "series": [] },
            "underwater": [],
        })
    };
    Ok(Json(json!({
        "bot_id": bot_id,
        "funding": if ledger_key == "live" { "real" } else { "virtual" },
        "points": times.len(),
        "tearsheet": ts,
    })))
}

async fn update_bot(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Path(bot_id): Path<String>,
    body: Option<Json<Value>>,
) -> ApiResult<Json<Value>> {
    let uid = user["id"].as_str().unwrap_or("");
    let mut bot = bots::get(&state, uid, &bot_id)?;
    let body = body.map(|Json(v)| v).unwrap_or_else(|| json!({}));
    let holding = bots::has_open_position(&bot, None);
    let kind = bots::bot_kind(&bot);
    let locked_keys: &[&str] = match kind {
        "rebalance" => &["market", "model", "assets"],
        "rotation" => &["market", "preset", "universe"],
        "scalp" => &["market", "source", "condition_seq"],
        "multi_daytrade" => &["market", "strategy"],
        "dca" | "webhook" => &["market", "symbol"],
        _ => &["market", "symbol", "strategy"],
    };
    if holding {
        if let Some(bo) = body.as_object() {
            if locked_keys
                .iter()
                .any(|k| bo.get(*k).is_some_and(|v| Some(v) != bot.get(*k)))
            {
                return Err(ApiError::conflict(
                    "bot_has_position",
                    "보유 중인 봇은 종목·전략(이론)을 바꿀 수 없습니다",
                ));
            }
        }
    }
    let fields = bots::validate(&state, uid, &body, Some(&bot))?;
    let new_cap = fields["capital"].as_f64().unwrap_or(0.0);
    let old_cap = bot["capital"].as_f64().unwrap_or(0.0);
    if (new_cap - old_cap).abs() > 1e-9 && !bots::has_open_position(&bot, Some("paper")) {
        let cur_cash = bot["state"]["paper"]["cash"].as_f64().unwrap_or(0.0);
        bot["state"]["paper"]["cash"] = json!(cur_cash + (new_cap - old_cap));
    }
    let prev_extractor = bot.get("extractor").cloned();
    let prev_universe = bot.get("universe").cloned();
    let prev_custom = bot.get("custom_symbols").cloned();
    let prev_extract_mode = bot.get("extract_mode").cloned();
    let prev_locked = bot.get("locked_symbols").cloned();
    if let (Some(dst), Some(src)) = (bot.as_object_mut(), fields.as_object()) {
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
    }
    bots::log(&state, &bot, "config", "설정이 변경되었습니다", "info", None).await;
    let mut saved = bots::save(&state, &mut bot);
    if executor::is_multi_daytrade(&saved)
        && (saved.get("extractor") != prev_extractor.as_ref()
            || saved.get("universe") != prev_universe.as_ref()
            || saved.get("custom_symbols") != prev_custom.as_ref()
            || saved.get("extract_mode") != prev_extract_mode.as_ref()
            || saved.get("locked_symbols") != prev_locked.as_ref())
    {
        multi_daytrade::initialize_candidates(&state, &mut saved).await;
    }
    Ok(Json(json!({ "bot": bots::public(&saved) })))
}

async fn delete_bot(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Path(bot_id): Path<String>,
) -> ApiResult<Json<Value>> {
    let uid = user["id"].as_str().unwrap_or("");
    let bot = bots::get(&state, uid, &bot_id)?;
    let has_pend = bot["state"]["live"]["pending"]
        .as_array()
        .is_some_and(|a| !a.is_empty());
    if bots::has_open_position(&bot, Some("live")) || has_pend {
        return Err(ApiError::conflict(
            "bot_has_position",
            "실거래 보유분이나 미체결 주문이 있는 봇은 삭제할 수 없습니다",
        ));
    }
    bots::delete(&state, &bot_id);
    Ok(Json(json!({ "ok": true })))
}

async fn enable_bot(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Path(bot_id): Path<String>,
) -> ApiResult<Json<Value>> {
    let uid = user["id"].as_str().unwrap_or("");
    let mut bot = bots::get(&state, uid, &bot_id)?;
    need_toss(&state, uid)?;
    protections::acknowledge_on_enable(&mut bot);
    bot["enabled"] = json!(true);
    let mode_lbl = match bot["mode"].as_str().unwrap_or("paper") {
        "paper" => "모의",
        "semi" => "승인 후 주문(반자동)",
        _ => "실거래",
    };
    bots::log(&state, &bot, "config", &format!("켜짐 ({mode_lbl})"), "info", None).await;
    let saved = bots::save(&state, &mut bot);
    Ok(Json(json!({ "bot": bots::public(&saved) })))
}

async fn disable_bot(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Path(bot_id): Path<String>,
) -> ApiResult<Json<Value>> {
    let uid = user["id"].as_str().unwrap_or("");
    let mut bot = bots::get(&state, uid, &bot_id)?;
    bot["enabled"] = json!(false);
    bots::log(
        &state,
        &bot,
        "config",
        "꺼짐 (이미 들어간 주문·보유는 그대로입니다)",
        "info",
        None,
    )
    .await;
    let saved = bots::save(&state, &mut bot);
    Ok(Json(json!({ "bot": bots::public(&saved) })))
}

async fn set_mode(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Path(bot_id): Path<String>,
    body: Option<Json<Value>>,
) -> ApiResult<Json<Value>> {
    let uid = user["id"].as_str().unwrap_or("");
    let mut bot = bots::get(&state, uid, &bot_id)?;
    let body = body.map(|Json(v)| v).unwrap_or_else(|| json!({}));
    let mode = body.get("mode").and_then(|v| v.as_str()).unwrap_or("");
    if !matches!(mode, "paper" | "semi" | "live") {
        return Err(ApiError::code_only(400, "invalid_mode"));
    }
    let prev_mode = bot["mode"].as_str().unwrap_or("paper");
    if (mode == "semi" || mode == "live") && !(prev_mode == "live" && mode == "semi") {
        need_toss(&state, uid)?;
        let u = fresh_user(&state, &user);
        let code = body.get("otp_code").and_then(|v| v.as_str()).unwrap_or("");
        otp::verify(&state, &u, code)?;
    }
    bot["mode"] = json!(mode);
    bot["enabled"] = json!(false);
    let (msg, lvl) = match mode {
        "paper" => ("모의 모드로 전환", "info"),
        "semi" => (
            "승인 후 주문(반자동) 모드로 전환 (꺼진 상태 — 신호 발생 시 1클릭 승인 후 주문 전송)",
            "info",
        ),
        _ => ("실거래 모드로 전환 (꺼진 상태 — 켜면 실제 주문이 나갑니다)", "warn"),
    };
    bots::log(&state, &bot, "config", msg, lvl, None).await;
    let saved = bots::save(&state, &mut bot);
    Ok(Json(json!({ "bot": bots::public(&saved) })))
}

async fn approve_bot_order(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Path(bot_id): Path<String>,
    body: Option<Json<Value>>,
) -> ApiResult<Json<Value>> {
    let uid = user["id"].as_str().unwrap_or("");
    let mut bot = bots::get(&state, uid, &bot_id)?;
    need_toss(&state, uid)?;
    let u = fresh_user(&state, &user);
    let body = body.map(|Json(v)| v).unwrap_or_else(|| json!({}));
    semi::check_approval_id(&bot, &body)?;
    let otp_code = body
        .get("otp_code")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    if !otp_code.is_empty() {
        trading::unlock(&state, &u, otp_code)?;
    } else {
        trading::require_unlocked(&state, &u)?;
    }
    let res = semi::approve_proposal(&state, &mut bot, None).await?;
    let fresh_bot = bots::get(&state, uid, &bot_id)?;
    Ok(Json(json!({ "result": res, "bot": bots::public(&fresh_bot) })))
}

async fn skip_bot_order(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Path(bot_id): Path<String>,
    body: Option<Json<Value>>,
) -> ApiResult<Json<Value>> {
    let uid = user["id"].as_str().unwrap_or("");
    let mut bot = bots::get(&state, uid, &bot_id)?;
    let body = body.map(|Json(v)| v).unwrap_or_default();
    semi::check_approval_id(&bot, &body)?;
    semi::skip_proposal(&state, &mut bot).await?;
    let fresh_bot = bots::get(&state, uid, &bot_id)?;
    Ok(Json(json!({ "bot": bots::public(&fresh_bot) })))
}

async fn evaluate_bot(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Path(bot_id): Path<String>,
) -> ApiResult<Json<Value>> {
    let uid = user["id"].as_str().unwrap_or("");
    let mut bot = bots::get(&state, uid, &bot_id)?;
    need_toss(&state, uid)?;
    let market = bot["market"].as_str().unwrap_or("KR").to_string();
    let td = scheduler::target_date(&state, uid, &market, Utc::now()).await?;
    if executor::is_multi_daytrade(&bot) {
        let mut ev = multi_daytrade::preview_mut(&state, &mut bot, &td, false).await?;
        let fresh = bots::get(&state, uid, &bot_id).unwrap_or(bot);
        if let Some(obj) = ev.as_object_mut() {
            obj.insert("bot".to_string(), bots::public(&fresh));
        }
        return Ok(Json(ev));
    }
    Ok(Json(executor::preview(&state, &bot, &td).await?))
}

async fn refresh_bot_candidates(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Path(bot_id): Path<String>,
) -> ApiResult<Json<Value>> {
    let uid = user["id"].as_str().unwrap_or("");
    let mut bot = bots::get(&state, uid, &bot_id)?;
    if !executor::is_multi_daytrade(&bot) {
        return Err(ApiError::bad_request(
            "multi_daytrade_only",
            "후보 종목 재추출은 멀티 종목 단타 봇에서만 사용할 수 있습니다",
        ));
    }
    need_toss(&state, uid)?;
    let market = bot["market"].as_str().unwrap_or("KR").to_string();
    let td = scheduler::target_date(&state, uid, &market, Utc::now()).await?;
    let ev = multi_daytrade::preview_mut(&state, &mut bot, &td, true).await?;
    let fresh = bots::get(&state, uid, &bot_id).unwrap_or(bot);
    Ok(Json(json!({
        "bot": bots::public(&fresh),
        "evaluation": ev,
    })))
}

async fn run_bot_now(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Path(bot_id): Path<String>,
) -> ApiResult<Json<Value>> {
    let uid = user["id"].as_str().unwrap_or("");
    let mut bot = bots::get(&state, uid, &bot_id)?;
    if bot["mode"].as_str() != Some("paper") {
        return Err(ApiError::bad_request(
            "paper_only",
            "즉시 실행은 모의 모드에서만 가능합니다 (실거래는 스케줄러가 실행)",
        ));
    }
    need_toss(&state, uid)?;
    let market = bot["market"].as_str().unwrap_or("KR").to_string();
    let now = Utc::now();
    let sess = scheduler::active_session(&state, uid, &market, now)
        .await?
        .ok_or_else(|| {
            ApiError::conflict("market_closed", "정규장 시간에만 실행할 수 있습니다")
        })?;
    let res = if executor::is_scalp(&bot) {
        scalp::run_intraday(&state, &mut bot, &sess.0, now, sess.1, sess.2).await?
    } else if executor::is_multi_daytrade(&bot) {
        multi_daytrade::run_step(&state, &mut bot, &sess.0, now, sess.1, sess.2, true).await?
    } else if executor::is_closing_bet(&bot) {
        executor::run_closing_bet(&state, &mut bot, &sess.0, now, sess.1, sess.2, true).await?
    } else if executor::is_intraday(&bot) {
        executor::run_intraday(&state, &mut bot, &sess.0, now, sess.1, sess.2).await?
    } else {
        executor::run(&state, &mut bot, &sess.0).await?
    };
    let fresh_bot = bots::get(&state, uid, &bot_id)?;
    Ok(Json(json!({ "result": res, "bot": bots::public(&fresh_bot) })))
}

async fn manage_webhook_secret(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Path(bot_id): Path<String>,
    body: Option<Json<Value>>,
) -> ApiResult<Json<Value>> {
    let uid = user["id"].as_str().unwrap_or("");
    let mut bot = bots::get(&state, uid, &bot_id)?;
    let rotate = body
        .and_then(|Json(v)| v.get("rotate").and_then(|x| x.as_bool()))
        .unwrap_or(false);
    let secret = webhook::get_or_rotate_secret(&state, &mut bot, rotate).await?;
    Ok(Json(json!({ "secret": secret, "bot": bots::public(&bot) })))
}

async fn inbound_webhook(
    State(state): State<AppState>,
    Path(bot_id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<Json<Value>> {
    let hdr_secret = headers
        .get("X-Webhook-Secret")
        .and_then(|v| v.to_str().ok());
    let ip = headers
        .get("X-Forwarded-For")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(',').next())
        .or_else(|| headers.get("X-Real-IP").and_then(|v| v.to_str().ok()))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "127.0.0.1".to_string());
    Ok(Json(
        webhook::receive_webhook_bytes(&state, &bot_id, &body, hdr_secret, &ip).await?,
    ))
}

async fn reset_bot(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Path(bot_id): Path<String>,
) -> ApiResult<Json<Value>> {
    let uid = user["id"].as_str().unwrap_or("");
    let mut bot = bots::get(&state, uid, &bot_id)?;
    if bot["mode"].as_str() != Some("paper") {
        return Err(ApiError::bad_request(
            "paper_only",
            "모의 모드 기록만 초기화할 수 있습니다",
        ));
    }
    let cap = bot["capital"].as_f64().unwrap_or(0.0);
    let kind = bots::bot_kind(&bot);
    bot["state"]["paper"] = if kind == "scalp" {
        scalp::empty_state(cap)
    } else if kind == "multi_daytrade" {
        multi_daytrade::empty_state(cap)
    } else if kind == "rebalance" || kind == "rotation" {
        bots::empty_rebalance_state(cap)
    } else {
        bots::empty_state(cap)
    };
    entry_timing::clear(&state, &bot_id);
    bots::log(&state, &bot, "config", "모의 기록 초기화", "info", None).await;
    let saved = bots::save(&state, &mut bot);
    Ok(Json(json!({ "bot": bots::public(&saved) })))
}

async fn inbound_telegram_webhook(
    State(state): State<AppState>,
    Path(user_id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<Json<Value>> {
    let secret = headers
        .get("x-telegram-bot-api-secret-token")
        .and_then(|v| v.to_str().ok());
    // Authenticate secret & user approval BEFORE parsing untrusted JSON (`MT-54`).
    telegram::verify_webhook_access(&state, &user_id, secret)?;
    let payload: Value = if body.is_empty() {
        json!({})
    } else {
        serde_json::from_slice(&body).map_err(|_| {
            ApiError::bad_request("invalid_json", "올바른 JSON 형식의 텔레그램 요청이 아닙니다")
        })?
    };
    let res = telegram::handle_webhook(&state, &user_id, secret, &payload).await?;
    Ok(Json(res))
}
