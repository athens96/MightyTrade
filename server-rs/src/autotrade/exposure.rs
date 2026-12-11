//! Cross-Bot Account Exposure Guard (MT-41).
//!
//! Enforces account-wide portfolio exposure ceilings across ALL bots belonging to the same user
//! and funding scope (`real` = `live`+`semi` vs `virtual` = `paper`), per market (`KR` vs `US`):
//! - Max combined exposure per single symbol (amount in KRW/USD and/or % of active bots capital)
//! - Max combined total invested across all bots (KRW/USD)
//! - Max number of concurrent distinct held symbols across all bots
//! - Max combined exposure per sector (% of active bots capital)
//!
//! Counts both open positions (`position` / `positions`) and unsettled `pending` BUY orders so
//! simultaneous bots cannot double-allocate past the configured ceiling.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

use crate::autotrade::bots;
use crate::errors::{ApiError, ApiResult};
use crate::state::AppState;

pub const EXPOSURE_GUARDS_COL: &str = "exposure_guards";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ExposureGuardConfig {
    #[serde(default)]
    pub enabled: bool,
    /// When true, also enforces the guard on `paper` (virtual) bots; default false (real/semi only).
    #[serde(default)]
    pub enforce_paper: bool,
    /// Max combined KRW exposure to any single KR stock across all bots (0 = unlimited).
    #[serde(default)]
    pub max_symbol_krw: f64,
    /// Max combined USD exposure to any single US stock across all bots (0 = unlimited).
    #[serde(default)]
    pub max_symbol_usd: f64,
    /// Max combined single-symbol weight (%) of total active bots capital in that market & scope (0 = unlimited).
    #[serde(default)]
    pub max_symbol_weight_pct: f64,
    /// Max combined KRW invested across all KR bots (0 = unlimited).
    #[serde(default)]
    pub max_total_invested_krw: f64,
    /// Max combined USD invested across all US bots (0 = unlimited).
    #[serde(default)]
    pub max_total_invested_usd: f64,
    /// Max distinct symbols held simultaneously across all bots in a market & scope (0 = unlimited).
    #[serde(default)]
    pub max_concurrent_symbols: usize,
    /// Max combined sector weight (%) of total active bots capital in that market & scope (0 = unlimited).
    #[serde(default)]
    pub max_sector_weight_pct: f64,
}

impl ExposureGuardConfig {
    pub fn validate(&self) -> ApiResult<()> {
        let check_nonneg = |name: &str, v: f64, hi: f64| -> ApiResult<()> {
            if !v.is_finite() || v < 0.0 || v > hi {
                return Err(ApiError::bad_request(
                    "invalid_exposure_guard",
                    format!("{name} 값은 0 ~ {hi} 범위의 숫자여야 합니다"),
                ));
            }
            Ok(())
        };
        check_nonneg("국내 단일 종목 한도(원)", self.max_symbol_krw, 1e13)?;
        check_nonneg("미국 단일 종목 한도(달러)", self.max_symbol_usd, 1e10)?;
        check_nonneg("단일 종목 최대 비중(%)", self.max_symbol_weight_pct, 100.0)?;
        check_nonneg("국내 총 투자금 합산 한도(원)", self.max_total_invested_krw, 1e13)?;
        check_nonneg("미국 총 투자금 합산 한도(달러)", self.max_total_invested_usd, 1e10)?;
        check_nonneg("섹터 최대 비중(%)", self.max_sector_weight_pct, 100.0)?;
        if self.max_concurrent_symbols > 200 {
            return Err(ApiError::bad_request(
                "invalid_exposure_guard",
                "동시 보유 종목 수 한도는 0 ~ 200 사이여야 합니다",
            ));
        }
        Ok(())
    }

    pub fn from_value(v: &Value) -> ApiResult<Self> {
        let cfg: Self = serde_json::from_value(v.clone()).map_err(|e| {
            ApiError::bad_request("invalid_exposure_guard", format!("노출 가드 설정 형식 오류: {e}"))
        })?;
        cfg.validate()?;
        Ok(cfg)
    }
}

pub fn load_config(state: &AppState, uid: &str) -> ExposureGuardConfig {
    state
        .store
        .get(EXPOSURE_GUARDS_COL, uid)
        .and_then(|v| serde_json::from_value::<ExposureGuardConfig>(v).ok())
        .unwrap_or_default()
}

pub fn save_config(state: &AppState, uid: &str, cfg: &ExposureGuardConfig) -> ApiResult<()> {
    cfg.validate()?;
    let val = serde_json::to_value(cfg).unwrap_or_else(|_| json!({}));
    state.store.put(EXPOSURE_GUARDS_COL, uid, val);
    Ok(())
}

/// Maps well-known KR / US equities & ETFs to intuitive Korean sector groups for concentration checks.
pub fn sector_of(market: &str, symbol: &str) -> &'static str {
    let s = symbol.trim().to_uppercase();
    if market.eq_ignore_ascii_case("KR") {
        match s.as_str() {
            "005930" | "000660" | "042700" | "058470" | "039030" | "009150" | "091160" | "381180" => "반도체·IT부품",
            "373220" | "006400" | "051910" | "247540" | "086520" | "305720" => "2차전지·화학",
            "005380" | "000270" | "012330" | "091180" => "자동차·모빌리티",
            "207940" | "068270" | "196170" | "028300" | "145020" | "214150" | "244580" => "바이오·헬스케어",
            "105560" | "055550" | "086790" | "032830" | "000810" | "138040" | "091170" | "102970" | "140700" => "금융·보험",
            "035420" | "035720" | "018260" | "293490" | "112040" | "067160" | "139260" => "인터넷·소프트웨어",
            "012450" | "329180" | "034020" | "277810" | "449450" | "466920" => "방산·조선·로봇",
            "005490" | "010130" | "015760" | "028260" => "철강·에너지·상사",
            "017670" | "030200" | "033780" | "035900" | "041510" | "257720" | "266360" => "통신·소비재·엔터",
            "069500" | "229200" | "360750" | "133690" | "381170" | "458730" | "161510" | "211560"
            | "148070" | "114260" | "153130" | "305080" | "453850" | "132030" | "261220" | "261240" | "329200" => "지수·채권·자산ETF",
            _ => "기타",
        }
    } else {
        match s.as_str() {
            "NVDA" | "AVGO" | "AMD" | "QCOM" | "TXN" | "AMAT" | "MU" | "LRCX" | "ADI" | "KLAC"
            | "ASML" | "MRVL" | "SMH" | "SOXX" => "반도체·AI",
            "AAPL" | "MSFT" | "GOOGL" | "GOOG" | "META" | "ORCL" | "CRM" | "ADBE" | "CSCO"
            | "ACN" | "IBM" | "INTU" | "NOW" | "PANW" | "CRWD" | "SNPS" | "CDNS" | "PLTR"
            | "APP" | "SHOP" | "DDOG" | "ZS" | "FTNT" | "NFLX" | "DIS" | "TMUS" | "VZ" | "T"
            | "CMCSA" | "XLK" | "XLC" => "빅테크·소프트웨어",
            "AMZN" | "TSLA" | "HD" | "MCD" | "LOW" | "BKNG" | "TJX" | "NKE" | "SBUX" | "GM"
            | "F" | "WMT" | "COST" | "PG" | "KO" | "PEP" | "PM" | "MO" | "CL" | "MDLZ" | "KMB"
            | "TGT" | "MELI" | "ABNB" | "XLY" | "XLP" => "소비재·커머스",
            "LLY" | "UNH" | "JNJ" | "ABBV" | "MRK" | "TMO" | "ABT" | "ISRG" | "AMGN" | "PFE"
            | "DHR" | "BMY" | "GILD" | "CVS" | "MDT" | "REGN" | "VRTX" | "XLV" | "XBI" => "헬스케어·바이오",
            "JPM" | "V" | "MA" | "BAC" | "WFC" | "GS" | "MS" | "BLK" | "SCHW" | "AXP" | "C"
            | "USB" | "CB" | "PGR" | "MET" | "PYPL" | "PNC" | "XLF" => "금융",
            "GE" | "CAT" | "RTX" | "HON" | "UNP" | "LMT" | "DE" | "UPS" | "BA" | "ETN" | "ADP"
            | "CTAS" | "XLI" | "ITA" => "산업·방산",
            "XOM" | "CVX" | "COP" | "SLB" | "EOG" | "PSX" | "NEE" | "SO" | "DUK" | "ED" | "D"
            | "LIN" | "FCX" | "XLE" | "XLU" | "XLB" => "에너지·소재·유틸리티",
            "AMT" | "PLD" | "O" | "SPG" | "PSA" | "VICI" | "XLRE" => "리츠·부동산",
            "SPY" | "QQQ" | "IWM" | "DIA" | "VTI" | "VEA" | "VWO" | "EWY" | "SCHD" | "VYM"
            | "JEPI" | "TLT" | "IEF" | "SHY" | "GLD" | "DBC" => "지수·채권·자산ETF",
            _ => "기타",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ScopeExposure {
    pub market: String,
    pub funding: String, // "real" | "virtual"
    pub bots_count: usize,
    pub total_capital: f64,
    pub total_invested: f64,
    pub symbol_exposure: HashMap<String, f64>,
    pub symbol_bots: HashMap<String, Vec<String>>,
    pub sector_exposure: HashMap<String, f64>,
}

impl ScopeExposure {
    pub fn held_symbols_count(&self) -> usize {
        self.symbol_exposure
            .values()
            .filter(|&&v| v > 1e-6)
            .count()
    }

    pub fn to_json(&self, cfg: &ExposureGuardConfig) -> Value {
        let r2 = |x: f64| (x * 100.0).round() / 100.0;
        let is_kr = self.market == "KR";
        let max_sym_amt = if is_kr { cfg.max_symbol_krw } else { cfg.max_symbol_usd };
        let max_tot_amt = if is_kr { cfg.max_total_invested_krw } else { cfg.max_total_invested_usd };

        let mut sym_rows: Vec<(String, f64)> = self
            .symbol_exposure
            .iter()
            .filter(|(_, &v)| v > 1e-6)
            .map(|(k, &v)| (k.clone(), v))
            .collect();
        sym_rows.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

        let symbols_json: Vec<Value> = sym_rows
            .iter()
            .take(15)
            .map(|(sym, val)| {
                let weight_pct = if self.total_capital > 0.0 {
                    val / self.total_capital * 100.0
                } else {
                    0.0
                };
                let bots_list = self.symbol_bots.get(sym).cloned().unwrap_or_default();
                let over_amt = cfg.enabled && max_sym_amt > 0.0 && *val >= max_sym_amt * 0.999;
                let over_wt = cfg.enabled && cfg.max_symbol_weight_pct > 0.0 && weight_pct >= cfg.max_symbol_weight_pct * 0.999;
                json!({
                    "symbol": sym,
                    "sector": sector_of(&self.market, sym),
                    "exposure": r2(*val),
                    "weight_pct": r2(weight_pct),
                    "bots": bots_list,
                    "bot_count": bots_list.len(),
                    "at_limit": over_amt || over_wt,
                })
            })
            .collect();

        let mut sec_rows: Vec<(String, f64)> = self
            .sector_exposure
            .iter()
            .filter(|(_, &v)| v > 1e-6)
            .map(|(k, &v)| (k.clone(), v))
            .collect();
        sec_rows.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

        let sectors_json: Vec<Value> = sec_rows
            .iter()
            .map(|(sec, val)| {
                let weight_pct = if self.total_capital > 0.0 {
                    val / self.total_capital * 100.0
                } else {
                    0.0
                };
                let at_limit = cfg.enabled
                    && cfg.max_sector_weight_pct > 0.0
                    && weight_pct >= cfg.max_sector_weight_pct * 0.999;
                json!({
                    "sector": sec,
                    "exposure": r2(*val),
                    "weight_pct": r2(weight_pct),
                    "at_limit": at_limit,
                })
            })
            .collect();

        let total_util_pct = if max_tot_amt > 0.0 {
            Some(r2((self.total_invested / max_tot_amt) * 100.0))
        } else if self.total_capital > 0.0 {
            Some(r2((self.total_invested / self.total_capital) * 100.0))
        } else {
            None
        };

        json!({
            "market": self.market,
            "currency": if is_kr { "KRW" } else { "USD" },
            "funding": self.funding,
            "bots_count": self.bots_count,
            "total_capital": r2(self.total_capital),
            "total_invested": r2(self.total_invested),
            "held_symbols_count": self.held_symbols_count(),
            "max_total_invested": r2(max_tot_amt),
            "total_utilization_pct": total_util_pct,
            "symbols": symbols_json,
            "sectors": sectors_json,
        })
    }
}

pub fn funding_of_bot(bot: &Value) -> &'static str {
    if matches!(bot["mode"].as_str(), Some("live" | "semi")) {
        "real"
    } else {
        "virtual"
    }
}

fn ledger_key_for_funding(funding: &str) -> &'static str {
    if funding == "real" { "live" } else { "paper" }
}

/// Computes current cross-bot exposure across all user bots in `(market, funding)`.
/// If `current_bot` is provided, its latest in-memory state replaces any stale stored copy of that bot ID.
pub fn compute_scope_exposure(
    user_bots: &[Value],
    market: &str,
    funding: &str,
    current_bot: Option<&Value>,
) -> ScopeExposure {
    let m_up = market.trim().to_uppercase();
    let ledger = ledger_key_for_funding(funding);
    let mut out = ScopeExposure {
        market: m_up.clone(),
        funding: funding.to_string(),
        ..Default::default()
    };

    let override_id = current_bot.and_then(|b| b.get("id").and_then(|v| v.as_str()));
    let mut merged: Vec<&Value> = Vec::with_capacity(user_bots.len() + 1);
    let mut saw_override = false;
    for b in user_bots {
        if override_id.is_some() && b.get("id").and_then(|v| v.as_str()) == override_id {
            if let Some(cb) = current_bot {
                merged.push(cb);
                saw_override = true;
            }
        } else {
            merged.push(b);
        }
    }
    if !saw_override {
        if let Some(cb) = current_bot {
            merged.push(cb);
        }
    }

    for b in merged {
        let bm = b
            .get("market")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_uppercase();
        if bm != m_up || funding_of_bot(b) != funding {
            continue;
        }
        out.bots_count += 1;
        let cap = if funding == "real" {
            bots::live_effective_capital(b)
        } else {
            b.get("capital").and_then(|v| v.as_f64()).unwrap_or(0.0)
        };
        if cap > 0.0 && cap.is_finite() {
            out.total_capital += cap;
        }

        let bot_name = b
            .get("name")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("봇")
            .to_string();
        let st = &b["state"][ledger];
        let mut bot_syms_seen: HashSet<String> = HashSet::new();

        let mut add_exp = |sym: &str, val: f64| {
            let sym_u = sym.trim().to_uppercase();
            if sym_u.is_empty() || !val.is_finite() || val <= 0.0 {
                return;
            }
            *out.symbol_exposure.entry(sym_u.clone()).or_insert(0.0) += val;
            out.total_invested += val;
            let sec = sector_of(&m_up, &sym_u).to_string();
            *out.sector_exposure.entry(sec).or_insert(0.0) += val;
            if bot_syms_seen.insert(sym_u.clone()) {
                out.symbol_bots.entry(sym_u).or_default().push(bot_name.clone());
            }
        };

        // 1. Multi-position map (`rebalance`, `rotation`, `multi_daytrade`, `scalp`)
        let last_prices = st.get("last_prices").and_then(|v| v.as_object());
        if let Some(pos_map) = st.get("positions").and_then(|v| v.as_object()) {
            for (sym, p) in pos_map {
                let q = p.get("qty").and_then(|v| v.as_f64()).unwrap_or(0.0);
                if q <= 0.0 {
                    continue;
                }
                let ep = p.get("entry_price").and_then(|v| v.as_f64()).unwrap_or(0.0);
                let px = last_prices
                    .and_then(|lp| lp.get(sym))
                    .and_then(|v| v.as_f64())
                    .filter(|&v| v > 0.0)
                    .unwrap_or(ep);
                add_exp(sym, q * px);
            }
        }

        // 2. Single-symbol position (`single`, `dca`, `webhook`)
        let single_q = st["position"]["qty"].as_f64().unwrap_or(0.0);
        if single_q > 0.0 {
            let sym = b.get("symbol").and_then(|v| v.as_str()).unwrap_or("");
            let ep = st["position"]["entry_price"].as_f64().unwrap_or(0.0);
            let px = st
                .get("last_price")
                .and_then(|v| v.as_f64())
                .filter(|&v| v > 0.0)
                .unwrap_or(ep);
            add_exp(sym, single_q * px);
        }

        // 3. Unsettled pending BUY orders (prevents parallel bots double-buying the same stock)
        if let Some(pending) = st.get("pending").and_then(|v| v.as_array()) {
            let default_sym = b.get("symbol").and_then(|v| v.as_str()).unwrap_or("");
            for p in pending {
                let side = p
                    .get("side")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_uppercase();
                if side != "BUY" {
                    continue;
                }
                let sym = p
                    .get("symbol")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or(default_sym);
                let qty = p.get("qty").and_then(|v| v.as_f64()).unwrap_or(0.0);
                let synced = p.get("synced").and_then(|v| v.as_f64()).unwrap_or(0.0);
                let rem_q = (qty - synced).max(0.0);
                let px = p
                    .get("signal_price")
                    .or_else(|| p.get("level"))
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0);
                if rem_q > 0.0 && px > 0.0 {
                    add_exp(sym, rem_q * px);
                }
            }
        }
    }

    out
}

#[derive(Debug, Clone)]
pub struct ExposureDecision {
    pub allowed_budget: f64,
    pub capped: bool,
    pub blocked: bool,
    pub reason: Option<String>,
    pub triggered_rule: Option<String>,
}

/// Pure buy-budget gate against `ExposureGuardConfig` and `ScopeExposure`.
pub fn evaluate_buy_budget(
    cfg: &ExposureGuardConfig,
    scope: &ScopeExposure,
    symbol: &str,
    proposed_budget: f64,
) -> ExposureDecision {
    if !cfg.enabled || proposed_budget <= 0.0 {
        return ExposureDecision {
            allowed_budget: proposed_budget.max(0.0),
            capped: false,
            blocked: false,
            reason: None,
            triggered_rule: None,
        };
    }

    let sym_u = symbol.trim().to_uppercase();
    let is_kr = scope.market == "KR";
    let fmt_amt = |v: f64| -> String {
        if is_kr {
            format!("{}원", (v.round() as i64))
        } else {
            format!("${v:.2}")
        }
    };

    let cur_sym = scope.symbol_exposure.get(&sym_u).copied().unwrap_or(0.0);
    let already_held = cur_sym > 1e-6;

    // 1. Concurrent distinct symbols limit
    if cfg.max_concurrent_symbols > 0 && !already_held {
        let held_cnt = scope.held_symbols_count();
        if held_cnt >= cfg.max_concurrent_symbols {
            return ExposureDecision {
                allowed_budget: 0.0,
                capped: true,
                blocked: true,
                reason: Some(format!(
                    "[통합 노출 가드] 동시 보유 종목 수 한도 도달 ({held_cnt}/{}종목) — {sym_u} 신규 매수 차단",
                    cfg.max_concurrent_symbols
                )),
                triggered_rule: Some("max_concurrent_symbols".to_string()),
            };
        }
    }

    let mut allowed = proposed_budget;
    let mut binding_rule: Option<String> = None;
    let mut binding_reason: Option<String> = None;

    let mut tighten = |headroom: f64, rule: &str, msg: String| {
        let h = headroom.max(0.0);
        if h < allowed - 1e-6 {
            allowed = h;
            binding_rule = Some(rule.to_string());
            binding_reason = Some(msg);
        }
    };

    // 2. Single-symbol absolute cap (KRW / USD)
    let max_sym_amt = if is_kr { cfg.max_symbol_krw } else { cfg.max_symbol_usd };
    if max_sym_amt > 0.0 {
        let rem = (max_sym_amt - cur_sym).max(0.0);
        tighten(
            rem,
            "max_symbol_amount",
            format!(
                "[통합 노출 가드] {sym_u} 단일 종목 합산 한도({}) 적용 — 현재 {}, 잔여 {}",
                fmt_amt(max_sym_amt),
                fmt_amt(cur_sym),
                fmt_amt(rem)
            ),
        );
    }

    // 3. Single-symbol weight % cap
    if cfg.max_symbol_weight_pct > 0.0 && scope.total_capital > 0.0 {
        let limit_amt = scope.total_capital * (cfg.max_symbol_weight_pct / 100.0);
        let rem = (limit_amt - cur_sym).max(0.0);
        tighten(
            rem,
            "max_symbol_weight_pct",
            format!(
                "[통합 노출 가드] {sym_u} 단일 종목 최대 비중({:.1}% · {}) 적용 — 현재 {}, 잔여 {}",
                cfg.max_symbol_weight_pct,
                fmt_amt(limit_amt),
                fmt_amt(cur_sym),
                fmt_amt(rem)
            ),
        );
    }

    // 4. Account-wide total invested cap (KRW / USD)
    let max_tot_amt = if is_kr {
        cfg.max_total_invested_krw
    } else {
        cfg.max_total_invested_usd
    };
    if max_tot_amt > 0.0 {
        let rem = (max_tot_amt - scope.total_invested).max(0.0);
        tighten(
            rem,
            "max_total_invested",
            format!(
                "[통합 노출 가드] 계좌 전체 총 투자금 한도({}) 적용 — 현재 {}, 잔여 {}",
                fmt_amt(max_tot_amt),
                fmt_amt(scope.total_invested),
                fmt_amt(rem)
            ),
        );
    }

    // 5. Sector concentration weight % cap
    if cfg.max_sector_weight_pct > 0.0 && scope.total_capital > 0.0 {
        let sec = sector_of(&scope.market, &sym_u);
        let cur_sec = scope.sector_exposure.get(sec).copied().unwrap_or(0.0);
        let limit_amt = scope.total_capital * (cfg.max_sector_weight_pct / 100.0);
        let rem = (limit_amt - cur_sec).max(0.0);
        tighten(
            rem,
            "max_sector_weight_pct",
            format!(
                "[통합 노출 가드] '{sec}' 섹터 합산 비중 한도({:.1}% · {}) 적용 — 현재 {}, 잔여 {}",
                cfg.max_sector_weight_pct,
                fmt_amt(limit_amt),
                fmt_amt(cur_sec),
                fmt_amt(rem)
            ),
        );
    }

    let capped = binding_rule.is_some();
    let blocked = capped && allowed <= 1e-6;
    ExposureDecision {
        allowed_budget: allowed,
        capped,
        blocked,
        reason: binding_reason,
        triggered_rule: binding_rule,
    }
}

/// Evaluates the user's Cross-Bot Exposure Guard for a bot's proposed buy budget.
/// Respects real vs virtual separation (`enforce_paper` controls whether paper bots are guarded).
pub fn check_buy_budget_for_bot(
    state: &AppState,
    bot: &Value,
    symbol: &str,
    proposed_budget: f64,
) -> ExposureDecision {
    let uid = bot["user_id"].as_str().unwrap_or("");
    let cfg = load_config(state, uid);
    let funding = funding_of_bot(bot);
    if !cfg.enabled || (funding == "virtual" && !cfg.enforce_paper) {
        return ExposureDecision {
            allowed_budget: proposed_budget.max(0.0),
            capped: false,
            blocked: false,
            reason: None,
            triggered_rule: None,
        };
    }
    let market = bot["market"].as_str().unwrap_or("KR");
    let user_bots = bots::list_for(state, uid);
    let scope = compute_scope_exposure(&user_bots, market, funding, Some(bot));
    evaluate_buy_budget(&cfg, &scope, symbol, proposed_budget)
}

/// Convenience helper for bot executors: caps a proposed whole-share `qty` according to the
/// Cross-Bot Exposure Guard and logs a plain-Korean warning if the buy was reduced or blocked.
pub async fn cap_buy_qty_and_log(
    state: &AppState,
    bot: &Value,
    symbol: &str,
    proposed_qty: i64,
    unit_cost: f64,
) -> i64 {
    if proposed_qty <= 0 || unit_cost <= 0.0 {
        return proposed_qty.max(0);
    }
    let proposed_budget = (proposed_qty as f64) * unit_cost;
    let dec = check_buy_budget_for_bot(state, bot, symbol, proposed_budget);
    if !dec.capped {
        return proposed_qty;
    }
    let capped_qty = (dec.allowed_budget / unit_cost).floor().max(0.0) as i64;
    let final_qty = capped_qty.min(proposed_qty);
    if final_qty < proposed_qty {
        let base_msg = dec
            .reason
            .unwrap_or_else(|| "[통합 노출 가드] 한도 초과로 매수 수량을 조정했습니다".to_string());
        let msg = if final_qty == 0 {
            format!("{base_msg} → 매수 차단 ({proposed_qty}주 → 0주)")
        } else {
            format!("{base_msg} → 수량 축소 ({proposed_qty}주 → {final_qty}주)")
        };
        bots::log(state, bot, "guard", &msg, "warn", None).await;
    }
    final_qty
}

/// Builds the full user-level exposure overview (config + real/virtual × KR/US snapshots)
/// for `/api/autotrade/exposure-guard` and `/api/autotrade/overview`.
pub fn build_exposure_overview(state: &AppState, uid: &str, user_bots: &[Value]) -> Value {
    let cfg = load_config(state, uid);
    let real_kr = compute_scope_exposure(user_bots, "KR", "real", None);
    let real_us = compute_scope_exposure(user_bots, "US", "real", None);
    let virt_kr = compute_scope_exposure(user_bots, "KR", "virtual", None);
    let virt_us = compute_scope_exposure(user_bots, "US", "virtual", None);

    json!({
        "config": cfg,
        "real": {
            "KR": real_kr.to_json(&cfg),
            "US": real_us.to_json(&cfg),
        },
        "virtual": {
            "KR": virt_kr.to_json(&cfg),
            "US": virt_us.to_json(&cfg),
        },
    })
}
