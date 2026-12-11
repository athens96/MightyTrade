//! No-code JSON DSL custom strategy engine & per-user storage (`MT-42`).
//!
//! Security & quant invariants:
//! - 100% declarative JSON rules — zero script evaluation or dynamic code execution.
//! - Strictly causal indicators only (`0..=i`, with `highest`/`lowest` shifted by 1 bar for clean
//!   Donchian breakout checks) — zero look-ahead bias by construction.
//! - Strict per-user tenant isolation in SQLite collection `custom_strategies`.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap};
use uuid::Uuid;

use crate::errors::{ApiError, ApiResult};
use crate::quant::engine::{Bars, Context, Order};
use crate::quant::indicators as ind;
use crate::quant::strategies::Strategy;
use crate::state::AppState;
use crate::storage::find_where;
use crate::users::repository::now_iso;

pub const COLLECTION: &str = "custom_strategies";
pub const CUSTOM_PREFIX: &str = "custom:";
const MAX_STRATEGIES_PER_USER: usize = 30;
const MAX_RULES_PER_SIDE: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperandKind {
    Close,
    Open,
    High,
    Low,
    Volume,
    Sma,
    Ema,
    Rsi,
    BbUpper,
    BbLower,
    Highest,
    Lowest,
    VolSma,
    Ibs,
    Macd,
    MacdSignal,
    RetPct,
    Const,
}

impl OperandKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Close => "close",
            Self::Open => "open",
            Self::High => "high",
            Self::Low => "low",
            Self::Volume => "volume",
            Self::Sma => "sma",
            Self::Ema => "ema",
            Self::Rsi => "rsi",
            Self::BbUpper => "bb_upper",
            Self::BbLower => "bb_lower",
            Self::Highest => "highest",
            Self::Lowest => "lowest",
            Self::VolSma => "vol_sma",
            Self::Ibs => "ibs",
            Self::Macd => "macd",
            Self::MacdSignal => "macd_signal",
            Self::RetPct => "ret_pct",
            Self::Const => "const",
        }
    }

    pub fn label_ko(&self) -> &'static str {
        match self {
            Self::Close => "종가",
            Self::Open => "시가",
            Self::High => "고가",
            Self::Low => "저가",
            Self::Volume => "거래량",
            Self::Sma => "단순 이평선(SMA)",
            Self::Ema => "지수 이평선(EMA)",
            Self::Rsi => "RSI",
            Self::BbUpper => "볼린저 상단",
            Self::BbLower => "볼린저 하단",
            Self::Highest => "직전 최고가",
            Self::Lowest => "직전 최저가",
            Self::VolSma => "평균 거래량",
            Self::Ibs => "장중 위치(IBS%)",
            Self::Macd => "MACD선",
            Self::MacdSignal => "MACD 시그널",
            Self::RetPct => "기간 수익률(%)",
            Self::Const => "고정 숫자",
        }
    }

    pub fn default_period(&self) -> Option<usize> {
        match self {
            Self::Sma | Self::Ema | Self::BbUpper | Self::BbLower | Self::Highest | Self::VolSma => {
                Some(20)
            }
            Self::Lowest => Some(10),
            Self::Rsi => Some(14),
            Self::RetPct => Some(5),
            _ => None,
        }
    }

    pub fn uses_period(&self) -> bool {
        self.default_period().is_some()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Operand {
    pub kind: OperandKind,
    #[serde(default)]
    pub period: Option<usize>,
    #[serde(default)]
    pub value: Option<f64>,
    #[serde(default)]
    pub mult: Option<f64>,
}

impl Operand {
    fn resolved_period(&self) -> usize {
        self.period
            .or_else(|| self.kind.default_period())
            .unwrap_or(0)
    }

    fn resolved_mult(&self) -> f64 {
        match self.kind {
            OperandKind::BbUpper | OperandKind::BbLower => self.mult.unwrap_or(2.0),
            _ => self.mult.unwrap_or(1.0),
        }
    }

    fn validate(&self, side_label: &str, idx: usize) -> Result<(), String> {
        match self.kind {
            OperandKind::Const => {
                let v = self.value.unwrap_or(0.0);
                if !v.is_finite() || v.abs() > 1e12 {
                    return Err(format!(
                        "{side_label} 조건 {}: 고정 숫자가 올바르지 않습니다",
                        idx + 1
                    ));
                }
            }
            OperandKind::Sma
            | OperandKind::Ema
            | OperandKind::Highest
            | OperandKind::Lowest
            | OperandKind::VolSma => {
                let p = self.resolved_period();
                if !(2..=250).contains(&p) {
                    return Err(format!(
                        "{side_label} 조건 {}: {} 기간은 2~250 사이여야 합니다",
                        idx + 1,
                        self.kind.label_ko()
                    ));
                }
            }
            OperandKind::Rsi => {
                let p = self.resolved_period();
                if !(2..=100).contains(&p) {
                    return Err(format!(
                        "{side_label} 조건 {}: RSI 기간은 2~100 사이여야 합니다",
                        idx + 1
                    ));
                }
            }
            OperandKind::BbUpper | OperandKind::BbLower => {
                let p = self.resolved_period();
                if !(5..=120).contains(&p) {
                    return Err(format!(
                        "{side_label} 조건 {}: 볼린저 기간은 5~120 사이여야 합니다",
                        idx + 1
                    ));
                }
                let k = self.resolved_mult();
                if !k.is_finite() || !(0.5..=5.0).contains(&k) {
                    return Err(format!(
                        "{side_label} 조건 {}: 볼린저 배수는 0.5~5.0 사이여야 합니다",
                        idx + 1
                    ));
                }
            }
            OperandKind::RetPct => {
                let p = self.resolved_period();
                if !(1..=250).contains(&p) {
                    return Err(format!(
                        "{side_label} 조건 {}: 수익률 기간은 1~250 사이여야 합니다",
                        idx + 1
                    ));
                }
            }
            _ => {}
        }

        if !matches!(self.kind, OperandKind::BbUpper | OperandKind::BbLower | OperandKind::Const) {
            if let Some(m) = self.mult {
                if !m.is_finite() || !(0.01..=100.0).contains(&m) {
                    return Err(format!(
                        "{side_label} 조건 {}: 배수는 0.01~100 사이여야 합니다",
                        idx + 1
                    ));
                }
            }
        }
        Ok(())
    }

    fn warmup(&self) -> usize {
        match self.kind {
            OperandKind::Sma | OperandKind::Ema | OperandKind::VolSma | OperandKind::Rsi => {
                self.resolved_period() + 1
            }
            OperandKind::BbUpper | OperandKind::BbLower => self.resolved_period() + 1,
            OperandKind::Highest | OperandKind::Lowest => self.resolved_period() + 2,
            OperandKind::RetPct => self.resolved_period() + 1,
            OperandKind::Macd | OperandKind::MacdSignal => 36,
            _ => 1,
        }
    }

    fn cache_key(&self) -> String {
        let p = self.resolved_period();
        let m = (self.resolved_mult() * 1000.0).round() as i64;
        let v = (self.value.unwrap_or(0.0) * 1000.0).round() as i64;
        format!("{}:{}:{}:{}", self.kind.as_str(), p, m, v)
    }

    fn describe_ko(&self) -> String {
        let p = self.resolved_period();
        let base = match self.kind {
            OperandKind::Const => {
                let v = self.value.unwrap_or(0.0);
                if (v - v.round()).abs() < 1e-6 {
                    format!("{}", v.round() as i64)
                } else {
                    format!("{v:.2}")
                }
            }
            OperandKind::Close => "종가".to_string(),
            OperandKind::Open => "시가".to_string(),
            OperandKind::High => "고가".to_string(),
            OperandKind::Low => "저가".to_string(),
            OperandKind::Volume => "거래량".to_string(),
            OperandKind::Sma => format!("{p}일 이평선"),
            OperandKind::Ema => format!("{p}일 지수이평"),
            OperandKind::Rsi => format!("RSI({p})"),
            OperandKind::BbUpper => format!("볼린저 상단({p}, {:.1}σ)", self.resolved_mult()),
            OperandKind::BbLower => format!("볼린저 하단({p}, {:.1}σ)", self.resolved_mult()),
            OperandKind::Highest => format!("직전 {p}일 최고가"),
            OperandKind::Lowest => format!("직전 {p}일 최저가"),
            OperandKind::VolSma => format!("{p}일 평균거래량"),
            OperandKind::Ibs => "IBS(%)".to_string(),
            OperandKind::Macd => "MACD선".to_string(),
            OperandKind::MacdSignal => "MACD 시그널".to_string(),
            OperandKind::RetPct => format!("{p}일 수익률(%)"),
        };

        if !matches!(self.kind, OperandKind::BbUpper | OperandKind::BbLower | OperandKind::Const) {
            let m = self.resolved_mult();
            if (m - 1.0).abs() > 1e-6 {
                return format!("{base}×{m:.2}");
            }
        }
        base
    }

    fn compute_series(&self, bars: &Bars) -> ind::Series {
        let n = bars.len();
        let p = self.resolved_period();
        let mut s: ind::Series = match self.kind {
            OperandKind::Close => bars.close.iter().copied().map(Some).collect(),
            OperandKind::Open => bars.open.iter().copied().map(Some).collect(),
            OperandKind::High => bars.high.iter().copied().map(Some).collect(),
            OperandKind::Low => bars.low.iter().copied().map(Some).collect(),
            OperandKind::Volume => bars.volume.iter().copied().map(Some).collect(),
            OperandKind::Sma => ind::sma(&bars.close, p),
            OperandKind::Ema => ind::ema(&bars.close, p),
            OperandKind::Rsi => ind::rsi(&bars.close, p),
            OperandKind::BbUpper => ind::bollinger(&bars.close, p, self.resolved_mult()).upper,
            OperandKind::BbLower => ind::bollinger(&bars.close, p, self.resolved_mult()).lower,
            // Shift by 1 bar so `close > highest(20)` tests breaking the *prior* 20-day high!
            OperandKind::Highest => {
                let raw = ind::highest(&bars.high, p);
                let mut shifted = vec![None; n];
                for i in 1..n {
                    shifted[i] = raw[i - 1];
                }
                shifted
            }
            OperandKind::Lowest => {
                let raw = ind::lowest(&bars.low, p);
                let mut shifted = vec![None; n];
                for i in 1..n {
                    shifted[i] = raw[i - 1];
                }
                shifted
            }
            OperandKind::VolSma => ind::sma(&bars.volume, p),
            OperandKind::Ibs => (0..n)
                .map(|i| {
                    let span = bars.high[i] - bars.low[i];
                    if span > 1e-12 {
                        Some(((bars.close[i] - bars.low[i]) / span * 100.0).clamp(0.0, 100.0))
                    } else {
                        Some(50.0)
                    }
                })
                .collect(),
            OperandKind::Macd => ind::macd(&bars.close, 12, 26, 9).macd,
            OperandKind::MacdSignal => ind::macd(&bars.close, 12, 26, 9).signal,
            OperandKind::RetPct => {
                let mut out = vec![None; n];
                for i in p..n {
                    let prev = bars.close[i - p];
                    if prev > 1e-12 {
                        out[i] = Some((bars.close[i] / prev - 1.0) * 100.0);
                    }
                }
                out
            }
            OperandKind::Const => {
                let v = self.value.unwrap_or(0.0);
                vec![Some(v); n]
            }
        };

        if !matches!(self.kind, OperandKind::BbUpper | OperandKind::BbLower | OperandKind::Const) {
            let m = self.resolved_mult();
            if (m - 1.0).abs() > 1e-9 {
                for slot in &mut s {
                    if let Some(v) = slot {
                        *v *= m;
                    }
                }
            }
        }
        s
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompareOp {
    Gt,
    Gte,
    Lt,
    Lte,
    CrossAbove,
    CrossBelow,
}

impl CompareOp {
    pub fn label_ko(&self) -> &'static str {
        match self {
            Self::Gt => ">",
            Self::Gte => "≥",
            Self::Lt => "<",
            Self::Lte => "≤",
            Self::CrossAbove => "상향 돌파 ↗",
            Self::CrossBelow => "하향 이탈 ↘",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogicOp {
    And,
    Or,
}

impl Default for LogicOp {
    fn default() -> Self {
        Self::And
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuleCondition {
    pub left: Operand,
    pub op: CompareOp,
    pub right: Operand,
}

impl RuleCondition {
    fn validate(&self, side_label: &str, idx: usize) -> Result<(), String> {
        self.left.validate(side_label, idx)?;
        self.right.validate(side_label, idx)?;
        Ok(())
    }

    fn warmup(&self) -> usize {
        let base = self.left.warmup().max(self.right.warmup());
        if matches!(self.op, CompareOp::CrossAbove | CompareOp::CrossBelow) {
            base + 1
        } else {
            base
        }
    }

    fn describe_ko(&self) -> String {
        format!(
            "{} {} {}",
            self.left.describe_ko(),
            self.op.label_ko(),
            self.right.describe_ko()
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomStrategyDef {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub entry_logic: LogicOp,
    pub entry_rules: Vec<RuleCondition>,
    #[serde(default)]
    pub exit_logic: LogicOp,
    #[serde(default)]
    pub exit_rules: Vec<RuleCondition>,
}

impl CustomStrategyDef {
    pub fn normalize_and_validate(&mut self) -> Result<(), String> {
        self.name = self.name.trim().chars().take(60).collect();
        self.description = self.description.trim().chars().take(240).collect();
        if self.name.is_empty() {
            return Err("전략 이름을 입력하세요 (1~60자)".to_string());
        }
        if self.entry_rules.is_empty() {
            return Err("매수(진입) 조건을 최소 1개 이상 추가하세요".to_string());
        }
        if self.entry_rules.len() > MAX_RULES_PER_SIDE {
            return Err(format!(
                "매수 조건은 최대 {MAX_RULES_PER_SIDE}개까지 설정할 수 있습니다"
            ));
        }
        if self.exit_rules.len() > MAX_RULES_PER_SIDE {
            return Err(format!(
                "매도 조건은 최대 {MAX_RULES_PER_SIDE}개까지 설정할 수 있습니다"
            ));
        }
        for (idx, r) in self.entry_rules.iter().enumerate() {
            r.validate("매수", idx)?;
        }
        for (idx, r) in self.exit_rules.iter().enumerate() {
            r.validate("매도", idx)?;
        }
        Ok(())
    }

    pub fn summary_ko(&self) -> String {
        let joiner = |op: LogicOp| match op {
            LogicOp::And => " 그리고 ",
            LogicOp::Or => " 또는 ",
        };
        let entry = self
            .entry_rules
            .iter()
            .map(|r| r.describe_ko())
            .collect::<Vec<_>>()
            .join(joiner(self.entry_logic));
        let exit = if self.exit_rules.is_empty() {
            "손절·익절 리스크 규칙만 사용".to_string()
        } else {
            self.exit_rules
                .iter()
                .map(|r| r.describe_ko())
                .collect::<Vec<_>>()
                .join(joiner(self.exit_logic))
        };
        format!("[매수] {entry} / [매도] {exit}")
    }
}

pub struct CustomDslStrategy {
    def: CustomStrategyDef,
    series: HashMap<String, ind::Series>,
    atr14: ind::Series,
}

impl CustomDslStrategy {
    pub fn new(mut def: CustomStrategyDef) -> Result<Self, String> {
        def.normalize_and_validate()?;
        Ok(Self {
            def,
            series: HashMap::new(),
            atr14: vec![],
        })
    }

    pub fn definition(&self) -> &CustomStrategyDef {
        &self.def
    }

    fn eval_rule(&self, rule: &RuleCondition, i: usize) -> Option<bool> {
        let ls = self.series.get(&rule.left.cache_key())?;
        let rs = self.series.get(&rule.right.cache_key())?;
        let l1 = (*ls.get(i)?)?;
        let r1 = (*rs.get(i)?)?;
        let res = match rule.op {
            CompareOp::Gt => l1 > r1,
            CompareOp::Gte => l1 >= r1,
            CompareOp::Lt => l1 < r1,
            CompareOp::Lte => l1 <= r1,
            CompareOp::CrossAbove => {
                if i < 1 {
                    return None;
                }
                let l0 = (*ls.get(i - 1)?)?;
                let r0 = (*rs.get(i - 1)?)?;
                l0 <= r0 && l1 > r1
            }
            CompareOp::CrossBelow => {
                if i < 1 {
                    return None;
                }
                let l0 = (*ls.get(i - 1)?)?;
                let r0 = (*rs.get(i - 1)?)?;
                l0 >= r0 && l1 < r1
            }
        };
        Some(res)
    }

    fn eval_group(&self, rules: &[RuleCondition], logic: LogicOp, i: usize) -> bool {
        if rules.is_empty() {
            return false;
        }
        match logic {
            LogicOp::And => rules.iter().all(|r| self.eval_rule(r, i) == Some(true)),
            LogicOp::Or => rules.iter().any(|r| self.eval_rule(r, i) == Some(true)),
        }
    }

    fn matched_reason(&self, rules: &[RuleCondition], i: usize, fallback: &str) -> String {
        let hit: Vec<String> = rules
            .iter()
            .filter(|r| self.eval_rule(r, i) == Some(true))
            .map(|r| r.describe_ko())
            .take(2)
            .collect();
        if hit.is_empty() {
            fallback.to_string()
        } else {
            hit.join(" & ")
        }
    }
}

impl Strategy for CustomDslStrategy {
    fn id(&self) -> &'static str {
        "custom_dsl"
    }

    fn params_json(&self) -> Value {
        json!({
            "name": self.def.name,
            "entry_count": self.def.entry_rules.len(),
            "exit_count": self.def.exit_rules.len(),
        })
    }

    fn warmup(&self) -> usize {
        let max_entry = self
            .def
            .entry_rules
            .iter()
            .map(|r| r.warmup())
            .max()
            .unwrap_or(2);
        let max_exit = self
            .def
            .exit_rules
            .iter()
            .map(|r| r.warmup())
            .max()
            .unwrap_or(2);
        max_entry.max(max_exit).max(2)
    }

    fn prepare(&mut self, bars: &Bars) {
        self.series.clear();
        let all_ops = self
            .def
            .entry_rules
            .iter()
            .chain(self.def.exit_rules.iter())
            .flat_map(|r| [&r.left, &r.right]);
        for op in all_ops {
            let k = op.cache_key();
            if !self.series.contains_key(&k) {
                self.series.insert(k, op.compute_series(bars));
            }
        }
        self.atr14 = ind::atr(&bars.high, &bars.low, &bars.close, 14);
    }

    fn on_bar(&self, i: usize, ctx: &Context) -> Vec<Order> {
        if !ctx.position.is_open() {
            if self.eval_group(&self.def.entry_rules, self.def.entry_logic, i) {
                let why = self.matched_reason(&self.def.entry_rules, i, "커스텀 매수 조건 충족");
                return vec![Order::market("buy", why)];
            }
        } else if !self.def.exit_rules.is_empty()
            && self.eval_group(&self.def.exit_rules, self.def.exit_logic, i)
        {
            let why = self.matched_reason(&self.def.exit_rules, i, "커스텀 매도 조건 충족");
            return vec![Order::market("sell", why)];
        }
        vec![]
    }

    fn chart_indicators(&self) -> Vec<Value> {
        let mut ma_periods: BTreeSet<usize> = BTreeSet::new();
        let mut bb_cfg: Option<(usize, f64)> = None;
        let mut rsi_n: Option<usize> = None;
        let mut has_macd = false;
        let mut donchian_hi: Option<usize> = None;
        let mut donchian_lo: Option<usize> = None;

        let all_ops = self
            .def
            .entry_rules
            .iter()
            .chain(self.def.exit_rules.iter())
            .flat_map(|r| [&r.left, &r.right]);

        for op in all_ops {
            match op.kind {
                OperandKind::Sma | OperandKind::Ema => {
                    ma_periods.insert(op.resolved_period());
                }
                OperandKind::BbUpper | OperandKind::BbLower => {
                    bb_cfg.get_or_insert((op.resolved_period(), op.resolved_mult()));
                }
                OperandKind::Rsi => {
                    rsi_n.get_or_insert(op.resolved_period());
                }
                OperandKind::Macd | OperandKind::MacdSignal => {
                    has_macd = true;
                }
                OperandKind::Highest => {
                    donchian_hi.get_or_insert(op.resolved_period());
                }
                OperandKind::Lowest => {
                    donchian_lo.get_or_insert(op.resolved_period());
                }
                _ => {}
            }
        }

        let mut out = Vec::new();
        if !ma_periods.is_empty() {
            let ps: Vec<i64> = ma_periods.into_iter().take(4).map(|p| p as i64).collect();
            out.push(json!({
                "id": "ma",
                "params": {
                    "p1": ps.first().copied().unwrap_or(0),
                    "p2": ps.get(1).copied().unwrap_or(0),
                    "p3": ps.get(2).copied().unwrap_or(0),
                    "p4": ps.get(3).copied().unwrap_or(0),
                }
            }));
        }
        if let Some((n, k)) = bb_cfg {
            out.push(json!({"id": "bb", "params": {"n": n as i64, "k": k}}));
        }
        if donchian_hi.is_some() || donchian_lo.is_some() {
            out.push(json!({
                "id": "donchian",
                "params": {
                    "upper": donchian_hi.unwrap_or(20) as i64,
                    "lower": donchian_lo.unwrap_or(10) as i64,
                }
            }));
        }
        if let Some(n) = rsi_n {
            out.push(json!({"id": "rsi", "params": {"n": n as i64}}));
        }
        if has_macd {
            out.push(json!({"id": "macd", "params": {"fast": 12, "slow": 26, "signal": 9}}));
        }
        out
    }

    fn last_atr(&self) -> Option<f64> {
        self.atr14.iter().rev().flatten().copied().next()
    }
}

// =========================================================================
// Catalog & Korean starter templates
// =========================================================================

pub fn catalog_and_templates_json() -> Value {
    json!({
        "operands": [
            {"kind": "close", "label": "종가", "uses_period": false, "uses_value": false, "uses_mult": true, "hint": "당일 마감 가격"},
            {"kind": "open", "label": "시가", "uses_period": false, "uses_value": false, "uses_mult": true, "hint": "당일 시작 가격"},
            {"kind": "high", "label": "고가", "uses_period": false, "uses_value": false, "uses_mult": true, "hint": "당일 최고 가격"},
            {"kind": "low", "label": "저가", "uses_period": false, "uses_value": false, "uses_mult": true, "hint": "당일 최저 가격"},
            {"kind": "sma", "label": "단순 이평선 (SMA)", "uses_period": true, "default_period": 20, "uses_value": false, "uses_mult": true, "hint": "최근 N일 평균 가격"},
            {"kind": "ema", "label": "지수 이평선 (EMA)", "uses_period": true, "default_period": 20, "uses_value": false, "uses_mult": true, "hint": "최근 가격에 가중치를 둔 평균"},
            {"kind": "rsi", "label": "RSI (0~100)", "uses_period": true, "default_period": 14, "uses_value": false, "uses_mult": false, "hint": "30 이하 과매도, 70 이상 과열"},
            {"kind": "bb_upper", "label": "볼린저 상단", "uses_period": true, "default_period": 20, "uses_value": false, "uses_mult": true, "default_mult": 2.0, "hint": "평균 + 배수×표준편차"},
            {"kind": "bb_lower", "label": "볼린저 하단", "uses_period": true, "default_period": 20, "uses_value": false, "uses_mult": true, "default_mult": 2.0, "hint": "평균 - 배수×표준편차"},
            {"kind": "highest", "label": "직전 N일 최고가", "uses_period": true, "default_period": 20, "uses_value": false, "uses_mult": true, "hint": "어제까지 N일 중 가장 비쌌던 가격"},
            {"kind": "lowest", "label": "직전 N일 최저가", "uses_period": true, "default_period": 10, "uses_value": false, "uses_mult": true, "hint": "어제까지 N일 중 가장 쌌던 가격"},
            {"kind": "volume", "label": "당일 거래량", "uses_period": false, "uses_value": false, "uses_mult": true, "hint": "당일 체결된 주식 수"},
            {"kind": "vol_sma", "label": "평균 거래량", "uses_period": true, "default_period": 20, "uses_value": false, "uses_mult": true, "hint": "N일 평균 거래량 (배수로 1.5배 등 설정)"},
            {"kind": "ibs", "label": "장중 위치 IBS (0~100)", "uses_period": false, "uses_value": false, "uses_mult": false, "hint": "저가 부근 마감이면 0, 고가 부근이면 100"},
            {"kind": "macd", "label": "MACD선 (12/26)", "uses_period": false, "uses_value": false, "uses_mult": false, "hint": "단기·장기 지수이평의 차이"},
            {"kind": "macd_signal", "label": "MACD 시그널 (9)", "uses_period": false, "uses_value": false, "uses_mult": false, "hint": "MACD선의 9일 이동평균"},
            {"kind": "ret_pct", "label": "기간 수익률 (%)", "uses_period": true, "default_period": 5, "uses_value": false, "uses_mult": false, "hint": "N일 전 대비 상승/하락률(%)"},
            {"kind": "const", "label": "고정 숫자", "uses_period": false, "uses_value": true, "default_value": 30, "uses_mult": false, "hint": "비교 기준 숫자 (예: RSI 30, 수익률 -5)"}
        ],
        "operators": [
            {"op": "gt", "label": "> (보다 큼)"},
            {"op": "gte", "label": "≥ (이상)"},
            {"op": "lt", "label": "< (보다 작음)"},
            {"op": "lte", "label": "≤ (이하)"},
            {"op": "cross_above", "label": "↗ 상향 돌파 (아래에서 위로)"},
            {"op": "cross_below", "label": "↘ 하향 이탈 (위에서 아래로)"}
        ],
        "templates": [
            {
                "id": "tpl_golden_vol",
                "badge": "추세 추종",
                "definition": {
                    "name": "골든크로스 + 거래량 폭발",
                    "description": "20일선이 60일선을 위로 뚫고 거래량이 평소보다 1.3배 넘게 터질 때 매수, 데드크로스 시 매도합니다.",
                    "entry_logic": "and",
                    "entry_rules": [
                        {"left": {"kind": "sma", "period": 20}, "op": "cross_above", "right": {"kind": "sma", "period": 60}},
                        {"left": {"kind": "volume"}, "op": "gt", "right": {"kind": "vol_sma", "period": 20, "mult": 1.3}}
                    ],
                    "exit_logic": "or",
                    "exit_rules": [
                        {"left": {"kind": "sma", "period": 20}, "op": "cross_below", "right": {"kind": "sma", "period": 60}}
                    ]
                }
            },
            {
                "id": "tpl_rsi_dip",
                "badge": "과매도 반등",
                "definition": {
                    "name": "상승장 RSI 눌림목 매수",
                    "description": "장기 추세(200일선 위)가 살아있을 때 RSI(14)가 35 아래로 눌리면 매수하고, RSI가 65 넘으면 수익 실현합니다.",
                    "entry_logic": "and",
                    "entry_rules": [
                        {"left": {"kind": "close"}, "op": "gt", "right": {"kind": "sma", "period": 200}},
                        {"left": {"kind": "rsi", "period": 14}, "op": "lt", "right": {"kind": "const", "value": 35}}
                    ],
                    "exit_logic": "or",
                    "exit_rules": [
                        {"left": {"kind": "rsi", "period": 14}, "op": "gt", "right": {"kind": "const", "value": 65}},
                        {"left": {"kind": "close"}, "op": "lt", "right": {"kind": "sma", "period": 200}}
                    ]
                }
            },
            {
                "id": "tpl_bb_ibs",
                "badge": "평균 회귀",
                "definition": {
                    "name": "볼린저 하단 + 저가 마감 반등",
                    "description": "주가가 볼린저 밴드 하단 아래로 과하게 빠지고 하루 저가 부근(IBS 25 미만)에 마감하면 매수, 20일 평균 회복 시 매도합니다.",
                    "entry_logic": "and",
                    "entry_rules": [
                        {"left": {"kind": "close"}, "op": "lt", "right": {"kind": "bb_lower", "period": 20, "mult": 2.0}},
                        {"left": {"kind": "ibs"}, "op": "lt", "right": {"kind": "const", "value": 25}}
                    ],
                    "exit_logic": "or",
                    "exit_rules": [
                        {"left": {"kind": "close"}, "op": "gt", "right": {"kind": "sma", "period": 20}}
                    ]
                }
            },
            {
                "id": "tpl_breakout_20",
                "badge": "돌파 매매",
                "definition": {
                    "name": "20일 신고가 돌파 + MACD 우위",
                    "description": "종가가 직전 20일 최고가를 돌파하고 MACD가 시그널선 위일 때 매수, 직전 10일 최저가 이탈 시 매도합니다.",
                    "entry_logic": "and",
                    "entry_rules": [
                        {"left": {"kind": "close"}, "op": "gt", "right": {"kind": "highest", "period": 20}},
                        {"left": {"kind": "macd"}, "op": "gt", "right": {"kind": "macd_signal"}}
                    ],
                    "exit_logic": "or",
                    "exit_rules": [
                        {"left": {"kind": "close"}, "op": "lt", "right": {"kind": "lowest", "period": 10}}
                    ]
                }
            }
        ]
    })
}

// =========================================================================
// Per-user SQLite storage CRUD
// =========================================================================

pub fn strip_prefix(raw_id: &str) -> &str {
    raw_id.strip_prefix(CUSTOM_PREFIX).unwrap_or(raw_id)
}

pub fn to_strategy_id(id: &str) -> String {
    format!("{CUSTOM_PREFIX}{}", strip_prefix(id))
}

pub fn is_custom_strategy_id(sid: &str) -> bool {
    sid.starts_with(CUSTOM_PREFIX)
}

fn format_record(rec: &Value) -> Value {
    let id = rec.get("id").and_then(|v| v.as_str()).unwrap_or("");
    let def_val = rec.get("definition").cloned().unwrap_or(Value::Null);
    let summary_ko = serde_json::from_value::<CustomStrategyDef>(def_val.clone())
        .map(|d| d.summary_ko())
        .unwrap_or_default();
    json!({
        "id": id,
        "strategy_id": to_strategy_id(id),
        "definition": def_val,
        "summary_ko": summary_ko,
        "created_at": rec.get("created_at").cloned().unwrap_or(Value::Null),
        "updated_at": rec.get("updated_at").cloned().unwrap_or(Value::Null),
    })
}

pub fn list_for_user(state: &AppState, uid: &str) -> Vec<Value> {
    let mut rows = find_where(state.store.as_ref(), COLLECTION, |r| {
        r.get("user_id").and_then(|v| v.as_str()) == Some(uid)
    });
    rows.sort_by(|a, b| {
        let ua = a.get("updated_at").and_then(|v| v.as_str()).unwrap_or("");
        let ub = b.get("updated_at").and_then(|v| v.as_str()).unwrap_or("");
        ub.cmp(ua)
    });
    rows.iter().map(format_record).collect()
}

pub fn get_record_for_user(state: &AppState, uid: &str, raw_id: &str) -> ApiResult<Value> {
    let id = strip_prefix(raw_id);
    let rec = state
        .store
        .get(COLLECTION, id)
        .filter(|r| r.get("user_id").and_then(|v| v.as_str()) == Some(uid))
        .ok_or_else(|| {
            ApiError::not_found(
                "custom_strategy_not_found",
                "해당 커스텀 전략을 찾을 수 없습니다",
            )
        })?;
    Ok(rec)
}

pub fn get_def_for_user(state: &AppState, uid: &str, raw_id: &str) -> ApiResult<CustomStrategyDef> {
    let rec = get_record_for_user(state, uid, raw_id)?;
    let mut def: CustomStrategyDef = serde_json::from_value(
        rec.get("definition").cloned().unwrap_or(Value::Null),
    )
    .map_err(|_| ApiError::bad_request("invalid_custom_strategy", "저장된 전략 정의가 손상되었습니다"))?;
    def.normalize_and_validate()
        .map_err(|e| ApiError::bad_request("invalid_custom_strategy", e))?;
    Ok(def)
}

pub fn build_strategy_for_user(
    state: &AppState,
    uid: &str,
    raw_id: &str,
) -> ApiResult<Box<dyn Strategy>> {
    let def = get_def_for_user(state, uid, raw_id)?;
    let strat = CustomDslStrategy::new(def)
        .map_err(|e| ApiError::bad_request("invalid_custom_strategy", e))?;
    Ok(Box::new(strat))
}

pub fn create_for_user(
    state: &AppState,
    uid: &str,
    mut def: CustomStrategyDef,
) -> ApiResult<Value> {
    if list_for_user(state, uid).len() >= MAX_STRATEGIES_PER_USER {
        return Err(ApiError::bad_request(
            "too_many_custom_strategies",
            format!("커스텀 전략은 최대 {MAX_STRATEGIES_PER_USER}개까지 저장할 수 있습니다"),
        ));
    }
    def.normalize_and_validate()
        .map_err(|e| ApiError::bad_request("invalid_custom_strategy", e))?;
    let id = format!("cs_{}", &Uuid::new_v4().simple().to_string()[..10]);
    let now = now_iso();
    let rec = state.store.put(
        COLLECTION,
        &id,
        json!({
            "user_id": uid,
            "definition": def,
            "created_at": now,
            "updated_at": now,
        }),
    );
    Ok(format_record(&rec))
}

pub fn update_for_user(
    state: &AppState,
    uid: &str,
    raw_id: &str,
    mut def: CustomStrategyDef,
) -> ApiResult<Value> {
    let existing = get_record_for_user(state, uid, raw_id)?;
    def.normalize_and_validate()
        .map_err(|e| ApiError::bad_request("invalid_custom_strategy", e))?;
    let id = strip_prefix(raw_id);
    let rec = state.store.put(
        COLLECTION,
        id,
        json!({
            "user_id": uid,
            "definition": def,
            "created_at": existing.get("created_at").cloned().unwrap_or_else(|| json!(now_iso())),
            "updated_at": now_iso(),
        }),
    );
    Ok(format_record(&rec))
}

pub fn delete_for_user(state: &AppState, uid: &str, raw_id: &str) -> ApiResult<()> {
    let _ = get_record_for_user(state, uid, raw_id)?;
    let id = strip_prefix(raw_id);
    state.store.delete(COLLECTION, id);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quant::engine::{run_backtest, Costs, Position, RiskRules};

    fn synthetic_bars(n: usize) -> Bars {
        let mut time = Vec::with_capacity(n);
        let mut open = Vec::with_capacity(n);
        let mut high = Vec::with_capacity(n);
        let mut low = Vec::with_capacity(n);
        let mut close = Vec::with_capacity(n);
        let mut volume = Vec::with_capacity(n);
        let mut px = 100.0;
        for i in 0..n {
            let wave = ((i as f64) * 0.17).sin() * 6.0 + ((i as f64) * 0.04).cos() * 4.0;
            let c = (px + wave * 0.25 + 0.12).max(20.0);
            let o = px;
            let h = o.max(c) * 1.015;
            let l = o.min(c) * 0.985;
            time.push(1_700_000_000 + (i as i64) * 86400);
            open.push(o);
            high.push(h);
            low.push(l);
            close.push(c);
            volume.push(100_000.0 + ((i % 7) as f64) * 25_000.0);
            px = c;
        }
        Bars {
            time,
            open,
            high,
            low,
            close,
            volume,
        }
    }

    #[test]
    fn custom_dsl_is_strictly_causal_prefix_invariant() {
        let def = CustomStrategyDef {
            name: "Golden + RSI".into(),
            description: "".into(),
            entry_logic: LogicOp::And,
            entry_rules: vec![
                RuleCondition {
                    left: Operand {
                        kind: OperandKind::Sma,
                        period: Some(5),
                        value: None,
                        mult: None,
                    },
                    op: CompareOp::CrossAbove,
                    right: Operand {
                        kind: OperandKind::Sma,
                        period: Some(15),
                        value: None,
                        mult: None,
                    },
                },
                RuleCondition {
                    left: Operand {
                        kind: OperandKind::Rsi,
                        period: Some(14),
                        value: None,
                        mult: None,
                    },
                    op: CompareOp::Gt,
                    right: Operand {
                        kind: OperandKind::Const,
                        period: None,
                        value: Some(45.0),
                        mult: None,
                    },
                },
            ],
            exit_logic: LogicOp::Or,
            exit_rules: vec![RuleCondition {
                left: Operand {
                    kind: OperandKind::Close,
                    period: None,
                    value: None,
                    mult: None,
                },
                op: CompareOp::Lt,
                right: Operand {
                    kind: OperandKind::Lowest,
                    period: Some(10),
                    value: None,
                    mult: None,
                },
            }],
        };

        let full = synthetic_bars(160);
        let mut mutated = full.clone();
        // Wildly mutate future bars after index 100
        for i in 101..160 {
            mutated.close[i] *= 4.0;
            mutated.high[i] *= 4.5;
            mutated.low[i] *= 0.5;
            mutated.volume[i] *= 10.0;
        }

        let mut s_full = CustomDslStrategy::new(def.clone()).unwrap();
        let mut s_mut = CustomDslStrategy::new(def).unwrap();
        s_full.prepare(&full);
        s_mut.prepare(&mutated);

        let flat_ctx = Context {
            equity: 10_000_000.0,
            cash: 10_000_000.0,
            position: Position::default(),
        };
        for i in 0..=100 {
            let a = s_full.on_bar(i, &flat_ctx);
            let b = s_mut.on_bar(i, &flat_ctx);
            assert_eq!(a.len(), b.len(), "look-ahead leak at bar {i}");
        }
    }

    #[test]
    fn custom_dsl_runs_full_backtest_and_emits_chart_indicators() {
        let def = CustomStrategyDef {
            name: "RSI 반등 테스트".into(),
            description: "테스트".into(),
            entry_logic: LogicOp::And,
            entry_rules: vec![RuleCondition {
                left: Operand {
                    kind: OperandKind::Rsi,
                    period: Some(6),
                    value: None,
                    mult: None,
                },
                op: CompareOp::Lt,
                right: Operand {
                    kind: OperandKind::Const,
                    period: None,
                    value: Some(45.0),
                    mult: None,
                },
            }],
            exit_logic: LogicOp::Or,
            exit_rules: vec![RuleCondition {
                left: Operand {
                    kind: OperandKind::Rsi,
                    period: Some(6),
                    value: None,
                    mult: None,
                },
                op: CompareOp::Gt,
                right: Operand {
                    kind: OperandKind::Const,
                    period: None,
                    value: Some(55.0),
                    mult: None,
                },
            }],
        };
        let bars = synthetic_bars(180);
        let mut strat = CustomDslStrategy::new(def).unwrap();
        let start = strat.warmup();
        let res = run_backtest(
            &bars,
            &mut strat,
            10_000_000.0,
            Costs::default(),
            start,
            true,
            RiskRules::default(),
            None,
            "off",
        )
        .expect("backtest should succeed");
        assert!(res["trades"].as_array().unwrap().len() >= 1);
        assert!(strat
            .chart_indicators()
            .iter()
            .any(|v| v["id"].as_str() == Some("rsi")));
    }
}
