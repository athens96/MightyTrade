//! Unified multi-bot control tower analytics & Paper-vs-Live execution scorecard (MT-9).

use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::autotrade::{bots, exposure, semi};
use crate::state::AppState;

pub const USD_KRW_REF: f64 = 1380.0;

fn rebal_label(k: &str) -> &'static str {
    match k {
        "daily" => "매일",
        "weekly" => "매주",
        "biweekly" => "격주(2주)",
        "monthly" => "매월 초",
        "quarterly" => "분기 초",
        "yearly" => "매년 초",
        "drift" => "비중 편차 이탈 시",
        _ => "매월 초",
    }
}

const WEEKDAY_LABELS: [&str; 5] = ["월요일", "화요일", "수요일", "목요일", "금요일"];

fn fx(market: &str) -> f64 {
    if market == "US" {
        USD_KRW_REF
    } else {
        1.0
    }
}

fn round_n(v: f64, dec: i32) -> f64 {
    let f = 10_f64.powi(dec);
    (v * f).round() / f
}

fn mode_sort_rank(mode: Option<&str>) -> u8 {
    match mode {
        Some("live") => 0,
        Some("semi") => 1,
        _ => 2,
    }
}

struct LedgerStats {
    return_pct: Option<f64>,
    trades: usize,
    win_rate_pct: Option<f64>,
}

fn ledger_trade_stats(bot: &Value, ledger: &str) -> LedgerStats {
    let st = &bot["state"][ledger];
    let cap = bot["capital"].as_f64().unwrap_or(0.0);
    let has_run = st.get("last_run_date").is_some_and(|v| !v.is_null())
        || st.get("equity").and_then(|v| v.as_array()).is_some_and(|a| !a.is_empty())
        || st.get("trades").and_then(|v| v.as_array()).is_some_and(|a| !a.is_empty())
        || st.get("rebalances").and_then(|v| v.as_array()).is_some_and(|a| !a.is_empty());
    let (eq, _) = bots::state_equity_and_invested(bot, ledger);
    let ret_pct = if cap > 0.0 && has_run {
        Some(round_n((eq / cap - 1.0) * 100.0, 2))
    } else {
        None
    };

    let kind = bots::bot_kind(bot);
    if kind == "rebalance" || kind == "rotation" {
        let rebs = st
            .get("rebalances")
            .and_then(|v| v.as_array())
            .map(|a| a.len())
            .unwrap_or(0);
        return LedgerStats {
            return_pct: ret_pct,
            trades: rebs,
            win_rate_pct: None,
        };
    }

    let trades_arr = st.get("trades").and_then(|v| v.as_array());
    let closed: Vec<&Value> = trades_arr
        .map(|arr| {
            arr.iter()
                .filter(|t| t.get("exit_date").is_some_and(|v| !v.is_null()))
                .collect()
        })
        .unwrap_or_default();
    let wins = closed
        .iter()
        .filter(|t| t.get("pnl").and_then(|v| v.as_f64()).unwrap_or(0.0) > 0.0)
        .count();
    let win_rate_pct = if !closed.is_empty() {
        Some(round_n(wins as f64 / closed.len() as f64 * 100.0, 1))
    } else {
        None
    };
    let trade_cnt = if kind != "dca" {
        closed.len()
    } else {
        st.get("dca_steps")
            .and_then(|v| v.as_u64())
            .map(|n| n as usize)
            .unwrap_or_else(|| trades_arr.map(|a| a.len()).unwrap_or(0))
    };

    LedgerStats {
        return_pct: ret_pct,
        trades: trade_cnt,
        win_rate_pct,
    }
}

fn summarize_group(group: &[&Value], ledger: &str) -> Value {
    let mut by_market = Map::new();
    let mut kr_eq = 0.0;
    let mut us_eq = 0.0;
    let mut cap_krw = 0.0;
    let mut eq_krw = 0.0;
    let mut inv_krw = 0.0;

    for m in ["KR", "US"] {
        let sub: Vec<&&Value> = group
            .iter()
            .filter(|b| b["market"].as_str() == Some(m))
            .collect();
        let cap: f64 = sub.iter().map(|b| b["capital"].as_f64().unwrap_or(0.0)).sum();
        let mut eq = 0.0;
        let mut inv = 0.0;
        let mut enabled = 0usize;
        for b in &sub {
            let (e, i) = bots::state_equity_and_invested(b, ledger);
            eq += e;
            inv += i;
            if b.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false) {
                enabled += 1;
            }
        }
        let pnl = eq - cap;
        let f = fx(m);
        cap_krw += cap * f;
        eq_krw += eq * f;
        inv_krw += inv * f;
        if m == "KR" {
            kr_eq = eq;
        } else {
            us_eq = eq * USD_KRW_REF;
        }
        by_market.insert(
            m.to_string(),
            json!({
                "bots": sub.len(),
                "enabled": enabled,
                "capital": round_n(cap, 2),
                "equity": round_n(eq, 2),
                "invested": round_n(inv, 2),
                "pnl": round_n(pnl, 2),
                "return_pct": if cap > 0.0 { round_n(pnl / cap * 100.0, 2) } else { 0.0 },
            }),
        );
    }

    let pnl_krw = eq_krw - cap_krw;
    let cash_krw = (eq_krw - inv_krw).max(0.0);
    let denom = kr_eq + us_eq;
    let enabled_total = group
        .iter()
        .filter(|b| b.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false))
        .count();
    let live_bots = group
        .iter()
        .filter(|b| b["mode"].as_str() == Some("live"))
        .count();
    let semi_bots = group
        .iter()
        .filter(|b| b["mode"].as_str() == Some("semi"))
        .count();
    let paper_bots = group
        .iter()
        .filter(|b| b["mode"].as_str() == Some("paper"))
        .count();
    let pending_approvals = group
        .iter()
        .filter(|b| semi::active_proposal(&b["state"][ledger], None).is_some())
        .count();
    let tripped = group
        .iter()
        .filter(|b| {
            b["state"][ledger]
                .get("tripped")
                .is_some_and(|v| !v.is_null())
        })
        .count();

    json!({
        "bots": group.len(),
        "enabled": enabled_total,
        "live_bots": live_bots,
        "semi_bots": semi_bots,
        "paper_bots": paper_bots,
        "pending_approvals": pending_approvals,
        "tripped": tripped,
        "capital_krw": cap_krw.round() as i64,
        "equity_krw": eq_krw.round() as i64,
        "invested_krw": inv_krw.round() as i64,
        "cash_krw": cash_krw.round() as i64,
        "pnl_krw": pnl_krw.round() as i64,
        "return_pct": if cap_krw > 0.0 { round_n(pnl_krw / cap_krw * 100.0, 2) } else { 0.0 },
        "kr_share_pct": if denom > 0.0 { round_n(kr_eq / denom * 100.0, 1) } else { 0.0 },
        "us_share_pct": if denom > 0.0 { round_n(us_eq / denom * 100.0, 1) } else { 0.0 },
        "by_market": Value::Object(by_market),
    })
}

fn bot_symbols(bot: &Value) -> Vec<String> {
    let kind = bots::bot_kind(bot);
    if kind == "rebalance" {
        return bot
            .get("assets")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.get("symbol").and_then(|s| s.as_str()))
                    .map(|s| s.to_uppercase())
                    .collect()
            })
            .unwrap_or_default();
    }
    if kind == "rotation" {
        let st = bots::state(bot);
        let mut out = Vec::new();
        if let Some(pos) = st.get("positions").and_then(|v| v.as_object()) {
            for (s, p) in pos {
                if p.get("qty").and_then(|v| v.as_f64()).unwrap_or(0.0) > 0.0 && !out.contains(s) {
                    out.push(s.clone());
                }
            }
        }
        if let Some(picks) = st.get("selected_picks").and_then(|v| v.as_array()) {
            for x in picks {
                if let Some(s) = x.get("symbol").and_then(|v| v.as_str()) {
                    let up = s.to_uppercase();
                    if !out.contains(&up) {
                        out.push(up);
                    }
                }
            }
        }
        return out;
    }
    if matches!(kind, "scalp" | "multi_daytrade") {
        let st = bots::state(bot);
        let mut out = Vec::new();
        if let Some(pos) = st.get("positions").and_then(|v| v.as_object()) {
            for (s, p) in pos {
                if p.get("qty").and_then(|v| v.as_f64()).unwrap_or(0.0) > 0.0 && !out.contains(s) {
                    out.push(s.clone());
                }
            }
        }
        if let Some(cs) = bot.get("custom_symbols").and_then(|v| v.as_array()) {
            for x in cs {
                if let Some(s) = x.as_str() {
                    let up = s.to_uppercase();
                    if !out.contains(&up) {
                        out.push(up);
                    }
                }
            }
        }
        return out;
    }
    let sym = bot
        .get("symbol")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_uppercase();
    if !sym.is_empty() && !sym.contains(':') && !sym.contains(',') {
        vec![sym]
    } else {
        vec![]
    }
}

fn next_schedule_label(bot: &Value) -> String {
    let kind = bots::bot_kind(bot);
    if kind == "multi_daytrade" {
        let max_p = bot.get("max_positions").and_then(|v| v.as_u64()).unwrap_or(2);
        let scan_n = bot.get("scan_limit").and_then(|v| v.as_u64()).unwrap_or(6);
        if bot.get("strategy").and_then(|v| v.as_str()) == Some("closing_bet") {
            return format!("상위 {scan_n}종목 추출 → 마감 25분 전 최대 {max_p}종목 종가베팅 · 익일 시초가 청산");
        }
        let tf = bots::bot_timeframe(bot);
        if tf != "1d" {
            return format!("장중 상위 {scan_n}종목 {tf} 멀티 스캔 · 최대 {max_p}종목 동시 운용 · 마감 10분 전 청산");
        }
        return format!("장중 상위 {scan_n}종목 돌파/갭 감시 · 최대 {max_p}종목 진입 · 익일 시초가 청산");
    }
    if kind == "scalp" {
        let win = bot.get("entry_window_mins").and_then(|v| v.as_i64()).unwrap_or(90);
        return if win > 0 {
            format!("장중 30초마다 체결강도 스캘핑 (진입 개장 {win}분 · 마감 10분 전 청산)")
        } else {
            "장중 30초마다 조건검색·체결강도 감시 · 마감 10분 전 청산".to_string()
        };
    }
    if kind == "webhook" {
        return "외부 웹훅 신호 수신 시 즉시 실행".to_string();
    }
    if kind == "dca" {
        let raw = bot.get("rebalance").and_then(|v| v.as_str()).unwrap_or("weekly");
        let cad = rebal_label(raw);
        if raw == "weekly" || raw == "biweekly" {
            let wd = WEEKDAY_LABELS[(bot.get("weekday").and_then(|v| v.as_u64()).unwrap_or(0) as usize) % 5];
            return format!("{cad} {wd} 장 시작 1분 뒤 적립");
        }
        return format!("{cad} 장 시작 1분 뒤 적립");
    }
    if kind == "rotation" {
        let cad = rebal_label(bot.get("rebalance").and_then(|v| v.as_str()).unwrap_or("weekly"));
        let top_n = bot.get("top_n").and_then(|v| v.as_u64()).unwrap_or(5);
        return format!("{cad} 상위 {top_n}종목 순환 점검");
    }
    if kind == "rebalance" {
        let cad = rebal_label(bot.get("rebalance").and_then(|v| v.as_str()).unwrap_or("monthly"));
        return format!("{cad} 비중 리밸런싱 점검");
    }
    if bot.get("strategy").and_then(|v| v.as_str()) == Some("closing_bet") {
        return "장 마감 25분 전 종가베팅 진입 · 다음 날 시초가 청산".to_string();
    }
    let tf = bots::bot_timeframe(bot);
    if tf != "1d" {
        return format!("장중 {tf} 봉 마감마다 · 마감 10분 전 청산");
    }
    "매일 장 시작 1분 뒤 일봉 신호 실행".to_string()
}

fn bot_has_ledger_activity(bot: &Value, ledger: &str) -> bool {
    let st = &bot["state"][ledger];
    st.get("last_run_date").is_some_and(|v| !v.is_null())
        || st
            .get("equity")
            .and_then(|v| v.as_array())
            .is_some_and(|a| !a.is_empty())
        || st
            .get("trades")
            .and_then(|v| v.as_array())
            .is_some_and(|a| !a.is_empty())
        || st
            .get("rebalances")
            .and_then(|v| v.as_array())
            .is_some_and(|a| !a.is_empty())
        || bots::has_open_position(bot, Some(ledger))
        || (ledger == "live"
            && st
                .get("realized")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0)
                .abs()
                > 1e-6)
}

fn symbol_display_name(
    bot: &Value,
    symbol: &str,
    pos_name: Option<&str>,
    extra_names: Option<&HashMap<(String, String), String>>,
) -> String {
    let up = symbol.trim().to_uppercase();
    if let Some(n) = pos_name
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case(&up))
    {
        return n.to_string();
    }
    if let Some(n) = bot
        .get("symbol_names")
        .and_then(|v| v.get(&up).or_else(|| v.get(symbol)))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case(&up))
    {
        return n.to_string();
    }
    if let Some(assets) = bot.get("assets").and_then(|v| v.as_array()) {
        for a in assets {
            if a.get("symbol")
                .and_then(|v| v.as_str())
                .is_some_and(|s| s.eq_ignore_ascii_case(&up))
            {
                if let Some(n) = a
                    .get("name")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case(&up))
                {
                    return n.to_string();
                }
            }
        }
    }
    let mkt_str = bot["market"].as_str().unwrap_or("KR").to_uppercase();
    if let Some(nm) = extra_names.and_then(|mp| mp.get(&(mkt_str.clone(), up.clone()))) {
        if !nm.trim().is_empty() && !nm.eq_ignore_ascii_case(&up) {
            return nm.clone();
        }
    }
    if let Ok(mkt) = crate::market::models::Market::parse(&mkt_str) {
        if let Some(nm) = crate::quant::screener::lookup_known_name(mkt, &up) {
            return nm;
        }
    }
    symbol.to_string()
}

fn format_qty_compact(qty: f64) -> String {
    if (qty - qty.round()).abs() < 1e-6 {
        format!("{}", qty.round() as i64)
    } else {
        format!("{:.2}", qty)
    }
}

fn bot_holdings(
    bot: &Value,
    ledger: &str,
    extra_names: Option<&HashMap<(String, String), String>>,
) -> Vec<Value> {
    let st = &bot["state"][ledger];
    let kind = bots::bot_kind(bot);
    let mut rows: Vec<(f64, Value)> = Vec::new();
    if matches!(kind, "rebalance" | "rotation" | "scalp" | "multi_daytrade") {
        let last_prices = st.get("last_prices").and_then(|v| v.as_object());
        if let Some(positions) = st.get("positions").and_then(|v| v.as_object()) {
            for (sym, p) in positions {
                let qty = p.get("qty").and_then(|v| v.as_f64()).unwrap_or(0.0);
                if qty <= 0.0 {
                    continue;
                }
                let entry_price = p.get("entry_price").and_then(|v| v.as_f64()).unwrap_or(0.0);
                let last_price = last_prices
                    .and_then(|lp| lp.get(sym))
                    .and_then(|v| v.as_f64())
                    .filter(|&x| x > 0.0)
                    .unwrap_or(entry_price);
                let market_value = qty * last_price;
                let ret_pct = if entry_price > 0.0 {
                    Some(round_n((last_price / entry_price - 1.0) * 100.0, 2))
                } else {
                    None
                };
                let name = symbol_display_name(
                    bot,
                    sym,
                    p.get("name").and_then(|v| v.as_str()),
                    extra_names,
                );
                rows.push((
                    market_value,
                    json!({
                        "symbol": sym,
                        "name": name,
                        "qty": round_n(qty, 4),
                        "entry_price": round_n(entry_price, 4),
                        "last_price": round_n(last_price, 4),
                        "market_value": round_n(market_value, 2),
                        "return_pct": ret_pct,
                    }),
                ));
            }
        }
    } else {
        let pos = &st["position"];
        let qty = pos.get("qty").and_then(|v| v.as_f64()).unwrap_or(0.0);
        if qty > 0.0 {
            let sym = bot
                .get("symbol")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_uppercase();
            let entry_price = pos
                .get("entry_price")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0);
            let last_price = st
                .get("last_price")
                .and_then(|v| v.as_f64())
                .filter(|&x| x > 0.0)
                .unwrap_or(entry_price);
            let market_value = qty * last_price;
            let ret_pct = if entry_price > 0.0 {
                Some(round_n((last_price / entry_price - 1.0) * 100.0, 2))
            } else {
                None
            };
            let name = symbol_display_name(bot, &sym, None, extra_names);
            rows.push((
                market_value,
                json!({
                    "symbol": sym,
                    "name": name,
                    "qty": round_n(qty, 4),
                    "entry_price": round_n(entry_price, 4),
                    "last_price": round_n(last_price, 4),
                    "market_value": round_n(market_value, 2),
                    "return_pct": ret_pct,
                }),
            ));
        }
    }
    rows.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    rows.into_iter().map(|(_, v)| v).collect()
}

fn group_equity_series(group: &[&Value], ledger: &str) -> Vec<Value> {
    if group.is_empty() {
        return vec![];
    }
    let mut all_dates = BTreeSet::new();
    for b in group {
        let st = &b["state"][ledger];
        if let Some(arr) = st.get("equity").and_then(|v| v.as_array()) {
            for pt in arr {
                if let Some(d) = pt.get("date").and_then(|v| v.as_str()) {
                    all_dates.insert(d.to_string());
                }
            }
        }
        if bot_has_ledger_activity(b, ledger) {
            if let Some(lrd) = st.get("last_run_date").and_then(|v| v.as_str()) {
                all_dates.insert(lrd.to_string());
            }
        }
    }
    if all_dates.is_empty() {
        return vec![];
    }
    let all_vec: Vec<String> = all_dates.into_iter().collect();
    let start = all_vec.len().saturating_sub(180);
    let sorted_dates = &all_vec[start..];
    let latest_date = sorted_dates.last().cloned();

    let maps: Vec<HashMap<String, f64>> = group
        .iter()
        .map(|b| {
            let mut mp = HashMap::new();
            let st = &b["state"][ledger];
            if let Some(arr) = st.get("equity").and_then(|v| v.as_array()) {
                for pt in arr {
                    if let (Some(d), Some(v)) = (
                        pt.get("date").and_then(|x| x.as_str()),
                        pt.get("value").and_then(|x| x.as_f64()),
                    ) {
                        mp.insert(d.to_string(), v);
                    }
                }
            }
            if bot_has_ledger_activity(b, ledger) {
                let (eq_now, _) = bots::state_equity_and_invested(b, ledger);
                if let Some(lrd) = st.get("last_run_date").and_then(|v| v.as_str()) {
                    if latest_date.as_deref() == Some(lrd) || !mp.contains_key(lrd) {
                        mp.insert(lrd.to_string(), eq_now);
                    }
                } else if let Some(ref ld) = latest_date {
                    if mp.contains_key(ld) {
                        mp.insert(ld.clone(), eq_now);
                    }
                }
            }
            mp
        })
        .collect();

    let mut last: Vec<f64> = group
        .iter()
        .map(|b| b["capital"].as_f64().unwrap_or(0.0))
        .collect();
    let cap_krw: f64 = group
        .iter()
        .map(|b| b["capital"].as_f64().unwrap_or(0.0) * fx(b["market"].as_str().unwrap_or("KR")))
        .sum();

    let mut out = Vec::with_capacity(sorted_dates.len());
    for d in sorted_dates {
        for (i, mp) in maps.iter().enumerate() {
            if let Some(&v) = mp.get(d) {
                last[i] = v;
            }
        }
        let eq_krw: f64 = last
            .iter()
            .enumerate()
            .map(|(i, &v)| v * fx(group[i]["market"].as_str().unwrap_or("KR")))
            .sum();
        let pnl_krw = eq_krw - cap_krw;
        out.push(json!({
            "date": d,
            "capital_krw": cap_krw.round() as i64,
            "equity_krw": eq_krw.round() as i64,
            "pnl_krw": pnl_krw.round() as i64,
            "return_pct": if cap_krw > 0.0 { round_n(pnl_krw / cap_krw * 100.0, 2) } else { 0.0 },
        }));
    }
    out
}

fn build_sheet_rows(
    group: &[&Value],
    ledger: &str,
    extra_names: Option<&HashMap<(String, String), String>>,
) -> Vec<Value> {
    let funding = if ledger == "paper" { "virtual" } else { "real" };
    let mut rows = Vec::with_capacity(group.len());
    for b in group {
        let mkt = b["market"].as_str().unwrap_or("KR");
        let f = fx(mkt);
        let cap = b["capital"].as_f64().unwrap_or(0.0);
        let (eq, inv) = bots::state_equity_and_invested(b, ledger);
        let pnl = eq - cap;
        let cash = if ledger == "paper" {
            b["state"]["paper"]
                .get("cash")
                .and_then(|v| v.as_f64())
                .unwrap_or((eq - inv).max(0.0))
        } else {
            (eq - inv).max(0.0)
        };
        let stats = ledger_trade_stats(b, ledger);
        let has_run = bot_has_ledger_activity(b, ledger);
        let holdings = bot_holdings(b, ledger, extra_names);
        let held_qty: f64 = holdings
            .iter()
            .filter_map(|h| h.get("qty").and_then(|v| v.as_f64()))
            .sum();
        let held_summary = if holdings.is_empty() {
            String::new()
        } else if holdings.len() == 1 {
            let h = &holdings[0];
            let nm = h["name"].as_str().unwrap_or(h["symbol"].as_str().unwrap_or(""));
            let q = h["qty"].as_f64().unwrap_or(0.0);
            format!("{nm} {}주", format_qty_compact(q))
        } else {
            let h = &holdings[0];
            let nm = h["name"].as_str().unwrap_or(h["symbol"].as_str().unwrap_or(""));
            format!("{nm} 외 {}종목", holdings.len() - 1)
        };
        let st = &b["state"][ledger];
        let prop = semi::active_proposal(st, None);
        rows.push(json!({
            "bot_id": b["id"],
            "name": b["name"],
            "market": mkt,
            "kind": bots::bot_kind(b),
            "category": bots::bot_category(b),
            "mode": b["mode"],
            "funding": funding,
            "enabled": b.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false),
            "capital": round_n(cap, 2),
            "capital_krw": (cap * f).round() as i64,
            "invested": round_n(inv, 2),
            "invested_krw": (inv * f).round() as i64,
            "cash": round_n(cash, 2),
            "cash_krw": (cash * f).round() as i64,
            "equity": round_n(eq, 2),
            "equity_krw": (eq * f).round() as i64,
            "pnl": round_n(pnl, 2),
            "pnl_krw": (pnl * f).round() as i64,
            "return_pct": stats.return_pct,
            "held_count": holdings.len(),
            "held_qty": round_n(held_qty, 4),
            "held_summary": held_summary,
            "holdings": holdings,
            "trades": stats.trades,
            "win_rate_pct": stats.win_rate_pct,
            "last_run_date": st.get("last_run_date").cloned().unwrap_or(Value::Null),
            "has_run": has_run,
            "pending_approval_orders": prop.as_ref().and_then(|p| p["orders"].as_array()).map(|a| a.len()).unwrap_or(0),
            "tripped": st.get("tripped").is_some_and(|v| !v.is_null()),
        }));
    }
    rows
}

fn combined_return_series(user_bots: &[Value]) -> Vec<Value> {
    let paper_bots: Vec<&Value> = user_bots
        .iter()
        .filter(|b| b["mode"].as_str() == Some("paper"))
        .collect();
    let live_bots: Vec<&Value> = user_bots
        .iter()
        .filter(|b| matches!(b["mode"].as_str(), Some("live" | "semi")))
        .collect();

    let mut all_dates = BTreeSet::new();
    for b in &paper_bots {
        if let Some(arr) = b["state"]["paper"]["equity"].as_array() {
            for pt in arr {
                if let Some(d) = pt.get("date").and_then(|v| v.as_str()) {
                    all_dates.insert(d.to_string());
                }
            }
        }
    }
    for b in &live_bots {
        if let Some(arr) = b["state"]["live"]["equity"].as_array() {
            for pt in arr {
                if let Some(d) = pt.get("date").and_then(|v| v.as_str()) {
                    all_dates.insert(d.to_string());
                }
            }
        }
    }
    if all_dates.is_empty() {
        return vec![];
    }
    let all_vec: Vec<String> = all_dates.into_iter().collect();
    let start = all_vec.len().saturating_sub(180);
    let sorted_dates = &all_vec[start..];

    let paper_maps: Vec<HashMap<String, f64>> = paper_bots
        .iter()
        .map(|b| {
            let mut mp = HashMap::new();
            if let Some(arr) = b["state"]["paper"]["equity"].as_array() {
                for pt in arr {
                    if let (Some(d), Some(v)) = (
                        pt.get("date").and_then(|x| x.as_str()),
                        pt.get("value").and_then(|x| x.as_f64()),
                    ) {
                        mp.insert(d.to_string(), v);
                    }
                }
            }
            mp
        })
        .collect();
    let live_maps: Vec<HashMap<String, f64>> = live_bots
        .iter()
        .map(|b| {
            let mut mp = HashMap::new();
            if let Some(arr) = b["state"]["live"]["equity"].as_array() {
                for pt in arr {
                    if let (Some(d), Some(v)) = (
                        pt.get("date").and_then(|x| x.as_str()),
                        pt.get("value").and_then(|x| x.as_f64()),
                    ) {
                        mp.insert(d.to_string(), v);
                    }
                }
            }
            mp
        })
        .collect();

    let mut paper_last: Vec<f64> = paper_bots
        .iter()
        .map(|b| b["capital"].as_f64().unwrap_or(0.0))
        .collect();
    let mut live_last: Vec<f64> = live_bots
        .iter()
        .map(|b| b["capital"].as_f64().unwrap_or(0.0))
        .collect();
    let paper_cap_krw: f64 = paper_bots
        .iter()
        .map(|b| b["capital"].as_f64().unwrap_or(0.0) * fx(b["market"].as_str().unwrap_or("KR")))
        .sum();
    let live_cap_krw: f64 = live_bots
        .iter()
        .map(|b| b["capital"].as_f64().unwrap_or(0.0) * fx(b["market"].as_str().unwrap_or("KR")))
        .sum();

    let mut paper_seen = false;
    let mut live_seen = false;
    let mut out = Vec::with_capacity(sorted_dates.len());
    for d in sorted_dates {
        for (i, mp) in paper_maps.iter().enumerate() {
            if let Some(&v) = mp.get(d) {
                paper_last[i] = v;
                paper_seen = true;
            }
        }
        for (i, mp) in live_maps.iter().enumerate() {
            if let Some(&v) = mp.get(d) {
                live_last[i] = v;
                live_seen = true;
            }
        }
        let p_eq: f64 = paper_last
            .iter()
            .enumerate()
            .map(|(i, &v)| v * fx(paper_bots[i]["market"].as_str().unwrap_or("KR")))
            .sum();
        let l_eq: f64 = live_last
            .iter()
            .enumerate()
            .map(|(i, &v)| v * fx(live_bots[i]["market"].as_str().unwrap_or("KR")))
            .sum();
        out.push(json!({
            "date": d,
            "paper_return_pct": if paper_seen && paper_cap_krw > 0.0 { Some(round_n((p_eq / paper_cap_krw - 1.0) * 100.0, 2)) } else { None },
            "live_return_pct": if live_seen && live_cap_krw > 0.0 { Some(round_n((l_eq / live_cap_krw - 1.0) * 100.0, 2)) } else { None },
        }));
    }
    out
}

fn all_referenced_symbols(bot: &Value) -> Vec<String> {
    let mut out = bot_symbols(bot);
    let mut push = |raw: &str| {
        let up = raw.trim().to_uppercase();
        if !up.is_empty() && !up.contains(':') && !up.contains(',') && !out.contains(&up) {
            out.push(up);
        }
    };
    for field in ["locked_symbols", "daily_locked_symbols", "custom_symbols"] {
        if let Some(arr) = bot.get(field).and_then(|v| v.as_array()) {
            for x in arr {
                if let Some(s) = x.as_str() {
                    push(s);
                }
            }
        }
    }
    for ledger in ["live", "paper"] {
        let st = &bot["state"][ledger];
        if let Some(pos) = st.get("positions").and_then(|v| v.as_object()) {
            for (s, _) in pos {
                push(s);
            }
        }
        if let Some(cands) = st.get("last_candidates").and_then(|v| v.as_array()) {
            for c in cands {
                if let Some(s) = c.get("symbol").and_then(|v| v.as_str()) {
                    push(s);
                }
            }
        }
        if let Some(picks) = st.get("selected_picks").and_then(|v| v.as_array()) {
            for p in picks {
                if let Some(s) = p.get("symbol").and_then(|v| v.as_str()) {
                    push(s);
                }
            }
        }
    }
    out
}

pub async fn resolve_names_for_bots(
    state: &AppState,
    uid: &str,
    user_bots: &[Value],
) -> HashMap<(String, String), String> {
    let mut kr_syms = Vec::new();
    let mut us_syms = Vec::new();
    for b in user_bots {
        let mkt = b["market"].as_str().unwrap_or("KR").to_uppercase();
        let existing_names = b.get("symbol_names").and_then(|v| v.as_object());
        for sym in all_referenced_symbols(b) {
            let has_name = existing_names
                .and_then(|m| m.get(&sym))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .is_some_and(|s| !s.is_empty() && !s.eq_ignore_ascii_case(&sym));
            if has_name {
                continue;
            }
            if mkt == "US" {
                if !us_syms.contains(&sym) {
                    us_syms.push(sym);
                }
            } else if !kr_syms.contains(&sym) {
                kr_syms.push(sym);
            }
        }
    }

    let (kr_map, us_map) = tokio::join!(
        async {
            if kr_syms.is_empty() {
                HashMap::new()
            } else {
                crate::market::resolve_symbol_names(state, uid, crate::market::models::Market::KR, &kr_syms).await
            }
        },
        async {
            if us_syms.is_empty() {
                HashMap::new()
            } else {
                crate::market::resolve_symbol_names(state, uid, crate::market::models::Market::US, &us_syms).await
            }
        }
    );

    let mut combined = HashMap::new();
    for (s, n) in kr_map {
        combined.insert(("KR".to_string(), s), n);
    }
    for (s, n) in us_map {
        combined.insert(("US".to_string(), s), n);
    }
    combined
}

pub fn enrich_public_bot_names(
    pub_bot: &mut Value,
    raw_bot: &Value,
    resolved: &HashMap<(String, String), String>,
) {
    let mkt = raw_bot["market"].as_str().unwrap_or("KR").to_uppercase();
    let syms = all_referenced_symbols(raw_bot);
    if syms.is_empty() {
        return;
    }
    let Some(obj) = pub_bot.as_object_mut() else {
        return;
    };
    let names_val = obj
        .entry("symbol_names".to_string())
        .or_insert_with(|| json!({}));
    if !names_val.is_object() {
        *names_val = json!({});
    }
    let Some(map) = names_val.as_object_mut() else {
        return;
    };
    for sym in syms {
        let already = map
            .get(&sym)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .is_some_and(|s| !s.is_empty() && !s.eq_ignore_ascii_case(&sym));
        if already {
            continue;
        }
        if let Some(nm) = resolved.get(&(mkt.clone(), sym.clone())) {
            map.insert(sym, json!(nm));
        }
    }
}

pub async fn build_overview_async(state: &AppState, uid: &str) -> Value {
    let user_bots = bots::list_for(state, uid);
    let resolved = resolve_names_for_bots(state, uid, &user_bots).await;
    let mut ov = build_overview_inner(&user_bots, Some(&resolved));
    if let Some(obj) = ov.as_object_mut() {
        obj.insert(
            "exposure_guard".to_string(),
            exposure::build_exposure_overview(state, uid, &user_bots),
        );
    }
    ov
}

pub fn build_overview(state: &AppState, uid: &str) -> Value {
    let user_bots = bots::list_for(state, uid);
    let mut ov = build_overview_inner(&user_bots, None);
    if let Some(obj) = ov.as_object_mut() {
        obj.insert(
            "exposure_guard".to_string(),
            exposure::build_exposure_overview(state, uid, &user_bots),
        );
    }
    ov
}

fn build_overview_inner(
    user_bots: &[Value],
    extra_names: Option<&HashMap<(String, String), String>>,
) -> Value {
    let paper_group: Vec<&Value> = user_bots
        .iter()
        .filter(|b| b["mode"].as_str() == Some("paper"))
        .collect();
    let live_group: Vec<&Value> = user_bots
        .iter()
        .filter(|b| matches!(b["mode"].as_str(), Some("live" | "semi")))
        .collect();

    let mut sym_buckets: BTreeMap<(String, String), Vec<&Value>> = BTreeMap::new();
    for b in user_bots {
        let mkt = b["market"].as_str().unwrap_or("").to_string();
        for sym in bot_symbols(b) {
            sym_buckets.entry((mkt.clone(), sym)).or_default().push(b);
        }
    }

    let mut duplicate_symbols = Vec::new();
    for ((mkt, sym), shared) in sym_buckets {
        if shared.len() < 2 {
            continue;
        }
        let live_active = shared
            .iter()
            .filter(|b| {
                matches!(b["mode"].as_str(), Some("live" | "semi"))
                    && b.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false)
            })
            .count();
        let b_list: Vec<Value> = shared
            .iter()
            .map(|b| {
                json!({
                    "id": b["id"],
                    "name": b["name"],
                    "mode": b["mode"],
                    "enabled": b.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false),
                    "category": bots::bot_category(b),
                })
            })
            .collect();
        duplicate_symbols.push(json!({
            "market": mkt,
            "symbol": sym,
            "live_conflict": live_active >= 2,
            "bots": b_list,
        }));
    }

    let mut sorted_bots: Vec<&Value> = user_bots.iter().collect();
    sorted_bots.sort_by(|a, b| {
        let ra = mode_sort_rank(a["mode"].as_str());
        let rb = mode_sort_rank(b["mode"].as_str());
        let ea = !a.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false);
        let eb = !b.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false);
        let ca = a.get("created_at").and_then(|v| v.as_str()).unwrap_or("");
        let cb = b.get("created_at").and_then(|v| v.as_str()).unwrap_or("");
        (ra, ea, ca).cmp(&(rb, eb, cb))
    });

    let mut upcoming = Vec::new();
    let mut pending_approvals_count = 0usize;
    let mut tripped_count = 0usize;
    for b in &sorted_bots {
        let st = bots::state(b);
        let prop = semi::active_proposal(st, None);
        if prop.is_some() {
            pending_approvals_count += 1;
        }
        if st.get("tripped").is_some_and(|v| !v.is_null()) {
            tripped_count += 1;
        }
        upcoming.push(json!({
            "bot_id": b["id"],
            "name": b["name"],
            "market": b["market"],
            "category": bots::bot_category(b),
            "mode": b["mode"],
            "enabled": b.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false),
            "schedule": next_schedule_label(b),
            "last_run_date": st.get("last_run_date").cloned().unwrap_or(Value::Null),
            "pending_approval_orders": prop.as_ref().and_then(|p| p["orders"].as_array()).map(|a| a.len()).unwrap_or(0),
            "tripped": st.get("tripped").is_some_and(|v| !v.is_null()),
        }));
    }

    let mut all_bps: Vec<f64> = Vec::new();
    let mut scorecard = Vec::new();
    for b in &sorted_bots {
        let p_stats = ledger_trade_stats(b, "paper");
        let l_stats = ledger_trade_stats(b, "live");
        let fills = b["state"]["live"]
            .get("fills")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let bot_bps: Vec<f64> = fills
            .iter()
            .filter_map(|f| f.get("slippage_bps").and_then(|v| v.as_f64()))
            .collect();
        all_bps.extend(bot_bps.iter().copied());
        let avg_bps = if !bot_bps.is_empty() {
            Some(round_n(
                bot_bps.iter().sum::<f64>() / bot_bps.len() as f64,
                2,
            ))
        } else {
            None
        };
        let gap_pct = match (l_stats.return_pct, p_stats.return_pct) {
            (Some(l), Some(p)) => Some(round_n(l - p, 2)),
            _ => None,
        };
        scorecard.push(json!({
            "bot_id": b["id"],
            "name": b["name"],
            "market": b["market"],
            "category": bots::bot_category(b),
            "mode": b["mode"],
            "enabled": b.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false),
            "paper_return_pct": p_stats.return_pct,
            "paper_trades": p_stats.trades,
            "paper_win_rate_pct": p_stats.win_rate_pct,
            "live_return_pct": l_stats.return_pct,
            "live_trades": l_stats.trades,
            "live_win_rate_pct": l_stats.win_rate_pct,
            "return_gap_pct": gap_pct,
            "fills_count": fills.len(),
            "avg_slippage_bps": avg_bps,
        }));
    }

    let enabled_bots = user_bots
        .iter()
        .filter(|b| b.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false))
        .count();
    let total_avg_bps = if !all_bps.is_empty() {
        Some(round_n(
            all_bps.iter().sum::<f64>() / all_bps.len() as f64,
            2,
        ))
    } else {
        None
    };

    let real_sorted: Vec<&Value> = sorted_bots
        .iter()
        .copied()
        .filter(|b| matches!(b["mode"].as_str(), Some("live" | "semi")))
        .collect();
    let virtual_sorted: Vec<&Value> = sorted_bots
        .iter()
        .copied()
        .filter(|b| b["mode"].as_str() == Some("paper"))
        .collect();

    json!({
        "total_bots": user_bots.len(),
        "enabled_bots": enabled_bots,
        "pending_approvals_count": pending_approvals_count,
        "tripped_count": tripped_count,
        "usd_krw_ref": USD_KRW_REF,
        "paper": summarize_group(&paper_group, "paper"),
        "live": summarize_group(&live_group, "live"),
        "live_series": group_equity_series(&live_group, "live"),
        "paper_series": group_equity_series(&paper_group, "paper"),
        "sheets": {
            "real": build_sheet_rows(&real_sorted, "live", extra_names),
            "virtual": build_sheet_rows(&virtual_sorted, "paper", extra_names),
        },
        "combined_equity": combined_return_series(user_bots),
        "duplicate_symbols": duplicate_symbols,
        "upcoming": upcoming,
        "execution": {
            "total_fills": all_bps.len(),
            "avg_slippage_bps": total_avg_bps,
            "items": scorecard,
        },
    })
}

/// Aggregates real/semi-auto bot fill slippage records for a given market ("KR" or "US")
/// so the Quant Lab backtester can automatically calibrate its slippage assumption from real fills.
pub fn compute_slippage_calibration(user_bots: &[Value], market: &str) -> Value {
    let m_up = market.trim().to_uppercase();
    let mut market_bps: Vec<f64> = Vec::new();
    let mut all_bps: Vec<f64> = Vec::new();
    let mut bot_count = 0usize;

    for b in user_bots {
        let bm = b
            .get("market")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_uppercase();
        let fills = b["state"]["live"]
            .get("fills")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let mut had_fill = false;
        for f in &fills {
            if let Some(bps) = f.get("slippage_bps").and_then(|v| v.as_f64()) {
                if bps.is_finite() {
                    all_bps.push(bps);
                    if bm == m_up {
                        market_bps.push(bps);
                        had_fill = true;
                    }
                }
            }
        }
        if had_fill {
            bot_count += 1;
        }
    }

    let (mut samples, scope) = if !market_bps.is_empty() {
        (market_bps, m_up.as_str())
    } else if !all_bps.is_empty() {
        (all_bps, "ALL")
    } else {
        (Vec::new(), m_up.as_str())
    };

    if samples.is_empty() {
        return json!({
            "market": m_up,
            "scope": scope,
            "has_live_data": false,
            "sample_count": 0,
            "bot_count": 0,
            "avg_slippage_bps": Value::Null,
            "median_slippage_bps": Value::Null,
            "p75_slippage_bps": Value::Null,
            "recommended_slippage_pct": 0.05,
            "conservative_slippage_pct": 0.08,
            "note": "아직 실전 체결 기록이 없어 기본값 0.05% (5.0bps)를 안내합니다. 실거래·반자동 체결이 쌓이면 자동으로 실전 평균을 제안합니다.",
        });
    }

    samples.sort_by(|a, b| a.total_cmp(b));
    let n = samples.len();
    let avg_bps = samples.iter().sum::<f64>() / n as f64;
    let median_bps = if n % 2 == 1 {
        samples[n / 2]
    } else {
        (samples[n / 2 - 1] + samples[n / 2]) / 2.0
    };
    let p75_idx = ((n as f64 - 1.0) * 0.75).round() as usize;
    let p75_bps = samples[p75_idx.min(n - 1)];

    // Clamp recommended pct safely: even if fills were favorable (negative bps), keep >= 0.01% floor
    let rec_pct = round_n((avg_bps.max(1.0) / 100.0).clamp(0.01, 2.0), 4);
    let cons_pct = round_n((p75_bps.max(avg_bps).max(1.0) / 100.0).clamp(0.01, 2.5), 4);
    let scope_lbl = if scope == "ALL" {
        "전체 시장 실전 체결"
    } else if scope == "KR" {
        "국내 실전 체결"
    } else {
        "미국 실전 체결"
    };
    let note = format!(
        "{scope_lbl} {n}건 기준 평균 슬리피지 {:.1}bps ({:.3}%) · 보수적 75% 구간 {:.1}bps ({:.3}%)",
        round_n(avg_bps, 2),
        rec_pct,
        round_n(p75_bps, 2),
        cons_pct
    );

    json!({
        "market": m_up,
        "scope": scope,
        "has_live_data": true,
        "sample_count": n,
        "bot_count": bot_count,
        "avg_slippage_bps": round_n(avg_bps, 2),
        "median_slippage_bps": round_n(median_bps, 2),
        "p75_slippage_bps": round_n(p75_bps, 2),
        "recommended_slippage_pct": rec_pct,
        "conservative_slippage_pct": cons_pct,
        "note": note,
    })
}

pub fn live_slippage_calibration(state: &AppState, uid: &str, market: &str) -> Value {
    let user_bots = bots::list_for(state, uid);
    compute_slippage_calibration(&user_bots, market)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_bot(
        id: &str,
        name: &str,
        market: &str,
        mode: &str,
        enabled: bool,
        capital: f64,
        paper_eq: f64,
        live_eq: f64,
        pos_qty: f64,
        pos_price: f64,
    ) -> Value {
        let pos_val = pos_qty * pos_price;
        json!({
            "id": id,
            "user_id": "u1",
            "kind": "single",
            "name": name,
            "market": market,
            "symbol": if market == "KR" { "005930" } else { "AAPL" },
            "strategy": "ma_cross",
            "capital": capital,
            "mode": mode,
            "enabled": enabled,
            "created_at": format!("2026-01-0{id}"),
            "state": {
                "paper": {
                    "position": { "qty": pos_qty, "entry_price": pos_price, "entry_date": "2026-01-10" },
                    "cash": (paper_eq - pos_val).max(0.0),
                    "last_price": pos_price,
                    "last_run_date": "2026-01-15",
                    "pending": [],
                    "trades": [],
                    "equity": [{ "date": "2026-01-15", "value": paper_eq }],
                },
                "live": {
                    "position": { "qty": pos_qty, "entry_price": pos_price, "entry_date": "2026-01-10" },
                    "last_price": pos_price,
                    "last_run_date": "2026-01-15",
                    "realized": live_eq - capital,
                    "pending": [],
                    "trades": [],
                    "equity": [{ "date": "2026-01-15", "value": live_eq }],
                }
            }
        })
    }

    #[test]
    fn summarize_group_separates_real_and_virtual_amounts() {
        let b_live = sample_bot("1", "실거래 KR", "KR", "live", true, 2_000_000.0, 2_000_000.0, 2_200_000.0, 10.0, 70_000.0);
        let b_semi = sample_bot("2", "반자동 US", "US", "semi", true, 1_000.0, 1_000.0, 1_100.0, 5.0, 100.0);
        let b_paper = sample_bot("3", "모의 KR", "KR", "paper", true, 5_000_000.0, 4_500_000.0, 5_000_000.0, 20.0, 50_000.0);

        let live_summary = summarize_group(&[&b_live, &b_semi], "live");
        let paper_summary = summarize_group(&[&b_paper], "paper");

        assert_eq!(live_summary["bots"], 2);
        assert_eq!(live_summary["live_bots"], 1);
        assert_eq!(live_summary["semi_bots"], 1);
        assert_eq!(live_summary["paper_bots"], 0);
        assert_eq!(live_summary["by_market"]["KR"]["capital"], 2_000_000.0);
        assert_eq!(live_summary["by_market"]["KR"]["equity"], 2_200_000.0);
        assert_eq!(live_summary["by_market"]["US"]["capital"], 1_000.0);
        assert_eq!(live_summary["by_market"]["US"]["equity"], 1_100.0);
        assert_eq!(live_summary["pnl_krw"], (200_000.0 + 100.0 * USD_KRW_REF).round() as i64);

        assert_eq!(paper_summary["bots"], 1);
        assert_eq!(paper_summary["paper_bots"], 1);
        assert_eq!(paper_summary["live_bots"], 0);
        assert_eq!(paper_summary["semi_bots"], 0);
        assert_eq!(paper_summary["capital_krw"], 5_000_000);
        assert_eq!(paper_summary["equity_krw"], 4_500_000);
        assert_eq!(paper_summary["pnl_krw"], -500_000);
        assert_eq!(paper_summary["invested_krw"], 1_000_000);
        assert_eq!(paper_summary["cash_krw"], 3_500_000);

        // bots::public exposes consistent funding tag and equity/invested metrics for both modes
        let pub_live = bots::public(&b_live);
        assert_eq!(pub_live["funding"], "real");
        assert_eq!(pub_live["state"]["equity_now"], 2_200_000.0);
        assert_eq!(pub_live["state"]["invested_now"], 700_000.0);
        assert_eq!(pub_live["state"]["pnl_now"], 200_000.0);

        let pub_paper = bots::public(&b_paper);
        assert_eq!(pub_paper["funding"], "virtual");
        assert_eq!(pub_paper["state"]["equity_now"], 4_500_000.0);
        assert_eq!(pub_paper["state"]["invested_now"], 1_000_000.0);
        assert_eq!(pub_paper["state"]["pnl_now"], -500_000.0);
    }

    #[test]
    fn mode_sort_rank_orders_real_before_virtual() {
        assert!(mode_sort_rank(Some("live")) < mode_sort_rank(Some("semi")));
        assert!(mode_sort_rank(Some("semi")) < mode_sort_rank(Some("paper")));
    }

    #[test]
    fn separate_series_and_sheets_isolate_real_and_virtual_timelines_and_holdings() {
        let mut b_live = sample_bot("1", "실거래 삼성", "KR", "live", true, 2_000_000.0, 2_050_000.0, 2_200_000.0, 10.0, 70_000.0);
        b_live["symbol_names"] = json!({ "005930": "삼성전자" });
        b_live["state"]["live"]["equity"] = json!([
            { "date": "2026-02-01", "value": 2_000_000.0 },
            { "date": "2026-02-02", "value": 2_200_000.0 }
        ]);
        b_live["state"]["live"]["last_run_date"] = json!("2026-02-02");

        let mut b_paper = sample_bot("2", "모의 애플", "US", "paper", true, 1_000.0, 1_150.0, 1_000.0, 5.0, 100.0);
        b_paper["symbol_names"] = json!({ "AAPL": "애플" });
        b_paper["state"]["paper"]["equity"] = json!([
            { "date": "2026-01-10", "value": 1_000.0 },
            { "date": "2026-01-11", "value": 1_080.0 },
            { "date": "2026-01-12", "value": 1_150.0 }
        ]);
        b_paper["state"]["paper"]["last_run_date"] = json!("2026-01-12");

        let live_series = group_equity_series(&[&b_live], "live");
        let paper_series = group_equity_series(&[&b_paper], "paper");

        // Timelines must stay completely independent (paper's January dates must not leak into live)
        assert_eq!(live_series.len(), 2);
        assert_eq!(live_series[0]["date"], "2026-02-01");
        assert_eq!(live_series[1]["date"], "2026-02-02");
        assert_eq!(live_series[1]["equity_krw"], 2_200_000);
        assert_eq!(live_series[1]["pnl_krw"], 200_000);
        assert_eq!(live_series[1]["return_pct"], 10.0);

        assert_eq!(paper_series.len(), 3);
        assert_eq!(paper_series[0]["date"], "2026-01-10");
        assert_eq!(paper_series[2]["date"], "2026-01-12");
        assert_eq!(paper_series[2]["return_pct"], 15.0);

        // Separate investment sheets keep real and virtual rows isolated with holdings metadata
        let real_sheet = build_sheet_rows(&[&b_live], "live", None);
        let virtual_sheet = build_sheet_rows(&[&b_paper], "paper", None);
        assert_eq!(real_sheet.len(), 1);
        assert_eq!(real_sheet[0]["funding"], "real");
        assert_eq!(real_sheet[0]["equity"], 2_200_000.0);
        assert_eq!(real_sheet[0]["held_count"], 1);
        assert_eq!(real_sheet[0]["held_summary"], "삼성전자 10주");

        assert_eq!(virtual_sheet.len(), 1);
        assert_eq!(virtual_sheet[0]["funding"], "virtual");
        assert_eq!(virtual_sheet[0]["equity"], 1_150.0);
        assert_eq!(virtual_sheet[0]["held_summary"], "애플 5주");

        // Individual bot public view exposes both ledgers independently
        let pub_live = bots::public(&b_live);
        assert_eq!(pub_live["ledgers"]["real"]["has_history"], true);
        assert_eq!(pub_live["ledgers"]["real"]["equity_now"], 2_200_000.0);
        assert_eq!(pub_live["ledgers"]["virtual"]["has_history"], true);
        assert_eq!(pub_live["ledgers"]["virtual"]["equity_now"], 2_050_000.0);
    }

    #[test]
    fn resolves_missing_symbol_names_via_known_dictionary_and_extra_map() {
        // Bot created without symbol_names (e.g., single swing bot or legacy multi bot)
        let mut b_kr = sample_bot("3", "단일 봇", "KR", "live", true, 1_000_000.0, 1_000_000.0, 1_100_000.0, 5.0, 70_000.0);
        b_kr["symbol"] = json!("005930");
        let sheet_kr = build_sheet_rows(&[&b_kr], "live", None);
        assert_eq!(sheet_kr[0]["held_summary"], "삼성전자 5주");

        // Mid-cap stock resolved via broker/external extra_names map
        let mut b_mid = sample_bot("4", "중소형 봇", "KR", "live", true, 1_000_000.0, 1_000_000.0, 1_050_000.0, 3.0, 45_000.0);
        b_mid["symbol"] = json!("042700");
        let mut extra = HashMap::new();
        extra.insert(("KR".to_string(), "042700".to_string()), "한미반도체".to_string());
        let sheet_mid = build_sheet_rows(&[&b_mid], "live", Some(&extra));
        assert_eq!(sheet_mid[0]["held_summary"], "한미반도체 3주");

        let mut pb = bots::public(&b_mid);
        enrich_public_bot_names(&mut pb, &b_mid, &extra);
        assert_eq!(pb["symbol_names"]["042700"], "한미반도체");
    }
}
