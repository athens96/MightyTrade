use axum::extract::State;
use axum::routing::post;
use axum::{Json, Router};
use serde_json::{json, Value};

use crate::ai::committee;
use crate::auth::extractors::AuthUser;
use crate::errors::ApiResult;
use crate::market::models::Market;
use crate::state::AppState;

pub fn router() -> Router<AppState> {
    Router::new().route("/committee/diagnose", post(diagnose_stock))
}

async fn diagnose_stock(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    body: Option<Json<Value>>,
) -> ApiResult<Json<Value>> {
    let uid = user["id"].as_str().unwrap_or("");
    let body = body.map(|Json(v)| v).unwrap_or_else(|| json!({}));
    let market = Market::parse(body.get("market").and_then(|v| v.as_str()).unwrap_or("KR"))?;
    let symbol = body.get("symbol").and_then(|v| v.as_str()).unwrap_or("");
    let mode = body.get("mode").and_then(|v| v.as_str());
    let provider = body.get("provider").and_then(|v| v.as_str());
    let order_context = body.get("order_context").filter(|v| !v.is_null()).cloned();
    let force_refresh = body
        .get("force_refresh")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let report = committee::diagnose(
        &state,
        uid,
        market,
        symbol,
        mode,
        provider,
        order_context,
        force_refresh,
    )
    .await?;
    Ok(Json(report))
}
