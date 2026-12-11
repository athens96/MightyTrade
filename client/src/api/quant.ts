import { api } from './client'
import type { Candle, Interval, Market } from './types'
import type { IndicatorConfig } from '../indicators/registry'

export type StrategyCategory = 'swing' | 'daytrade'

export interface StrategyParam {
  key: string
  label: string
  default: number
  min: number
  max: number
  step: number
  integer: boolean
}

export interface StrategyGuide {
  background?: string
  setup?: string[]
  execution?: string[]
  caution?: string
}

export interface StrategyMeta {
  id: string
  name: string
  category: StrategyCategory
  timeframe: Interval
  theory: string
  summary: string
  description: string
  guide?: StrategyGuide
  params: StrategyParam[]
}

export interface LiveSlippageCalibration {
  market: Market
  scope: string
  has_live_data: boolean
  sample_count: number
  bot_count: number
  avg_slippage_bps: number | null
  median_slippage_bps: number | null
  p75_slippage_bps: number | null
  recommended_slippage_pct: number
  conservative_slippage_pct: number
  note: string
}

export interface ExecutionModelConfig {
  realistic: boolean
  market?: Market
  vol_impact_coeff?: number
  vol_spread_factor?: number
  max_participation_pct?: number
  tick_round?: boolean
  strict_limit_fill?: boolean
  limit_buffer_bps?: number
}

export interface ExecutionStats {
  realistic: boolean
  tick_round: boolean
  strict_limit_fill: boolean
  fills_count: number
  avg_effective_slippage_bps: number
  max_effective_slippage_bps: number
  avg_tick_impact_bps: number
  unfilled_limit_orders: number
  volume_capped_fills: number
  max_volume_participation_pct: number
  total_slippage_cost: number
  summary_ko: string
}

export interface CostDefaults {
  capital: number
  currency: string
  commission_pct: number
  commission_source: 'toss' | 'default'
  tax_pct: number
  slippage_pct: number
  live_slippage?: LiveSlippageCalibration
}

type N = number | null

export interface Metrics {
  start_equity: number
  final_equity: number
  total_return_pct: N
  cagr_pct: N
  mdd_pct: N
  max_dd_days: N
  volatility_pct: N
  sharpe: N
  sortino: N
  calmar: N
  trades?: number
  win_rate_pct?: N
  avg_return_pct?: N
  avg_win_pct?: N
  avg_loss_pct?: N
  best_pct?: N
  worst_pct?: N
  profit_factor?: N
  avg_bars?: N
  exposure_pct?: N
  var_95_pct?: N
  cvar_95_pct?: N
  tail_ratio?: N
  ulcer_index?: N
  kelly_pct?: N
  omega?: N
  skew?: N
  kurtosis?: N
  alpha_pct?: N
  beta?: N
  up_capture_pct?: N
  down_capture_pct?: N
  correlation?: N
  info_ratio?: N
}

export interface MonthlyYearRow {
  year: number
  months: (number | null)[]
  ytd_pct: number | null
}

export interface MonthlyReturnsTable {
  years: MonthlyYearRow[]
  best_month: { ym: string; pct: number } | null
  worst_month: { ym: string; pct: number } | null
  positive_months: number
  total_months: number
}

export interface DrawdownEpisode {
  rank: number
  start_time: number
  start_date: string
  valley_time: number
  valley_date: string
  recovery_time: number | null
  recovery_date: string | null
  recovered: boolean
  depth_pct: number
  days_to_valley: number
  days_total: number
}

export interface RollingStatPoint {
  time: number
  date: string
  sharpe: number | null
  volatility_pct: number | null
  drawdown_pct: number
}

export interface UnderwaterPoint {
  time: number
  date: string
  drawdown_pct: number
}

export interface TearSheet {
  metrics: Metrics
  monthly_returns: MonthlyReturnsTable
  top_drawdowns: DrawdownEpisode[]
  rolling: {
    window: number
    series: RollingStatPoint[]
  }
  underwater: UnderwaterPoint[]
}

export interface BacktestTrade {
  entry_time: number
  entry_price: number
  qty: number
  entry_reason: string
  exit_time: number | null
  exit_price: number | null
  exit_reason: string
  pnl: N
  return_pct: N
  bars: number
  open: boolean
}

export interface EquityPoint {
  time: number
  equity: number
  benchmark: number
  drawdown: number
}

export type Period = '1y' | '3y' | '5y' | '10y' | 'max'

export interface RoiStep {
  minutes: number
  target_pct: number
}

export interface RiskRules {
  stop_loss_pct?: number
  take_profit_pct?: number
  trailing_stop_pct?: number
  roi_table?: RoiStep[]
}

export type MarketTimingMode = 'off' | 'block_buy' | 'half_size' | 'exit_all'

export interface MarketTimingRules {
  mode: MarketTimingMode
  benchmark?: string
  ma_short?: number
  ma_long?: number
}

export interface BacktestRequest {
  market: Market
  symbol: string
  strategy: string
  params: Record<string, number>
  risk?: RiskRules
  market_timing?: MarketTimingRules
  execution?: ExecutionModelConfig
  use_live_slippage?: boolean
  period: Period
  capital: number
  commission_pct: number
  tax_pct: number
  slippage_pct: number
}

export interface RiskAuditGate {
  id: string
  title: string
  status: 'pass' | 'warn' | 'fail'
  value: string
  detail: string
}

export interface CpcvReport {
  available: boolean
  mode: 'single_series' | 'multi_trial'
  trials?: number
  n_groups?: number
  k_test?: number
  splits?: number
  purge_bars?: number
  embargo_bars?: number
  pbo_pct: number | null
  mean_logit?: number
  oos_positive_pct?: number
  mean_is_sharpe?: number
  mean_oos_sharpe?: number
  median_oos_sharpe?: number
  min_oos_sharpe?: number
  max_oos_sharpe?: number
  degradation_ratio?: number
  status: 'pass' | 'warn' | 'fail'
  label: string
  summary_ko: string
}

export interface DiscreteAllocItem {
  symbol: string
  name: string
  price: number
  unit_cost: number
  target_weight_pct: number
  actual_weight_pct: number
  weight_diff_pct: number
  shares: number
  naive_shares: number
  amount: number
}

export interface DiscreteAllocationResult {
  market: Market
  currency: 'KRW' | 'USD'
  total_capital: number
  invested_amount: number
  leftover_cash: number
  naive_leftover_cash: number
  cash_saved: number
  cash_utilization_pct: number
  tracking_error_pct: number
  items: DiscreteAllocItem[]
  summary_ko: string
}

export interface RiskAudit {
  verdict: 'PASS' | 'CAUTION' | 'FAIL'
  verdict_label: string
  summary: string
  passed: number
  warned: number
  failed: number
  gates: RiskAuditGate[]
  cpcv?: CpcvReport
}

export interface BacktestResult {
  market: Market
  symbol: string
  strategy: string
  interval?: Interval
  params: Record<string, number>
  risk?: RiskRules
  market_timing?: MarketTimingRules
  capital: number
  currency: string
  period: { start: number; end: number }
  start_index: number
  candles: Candle[]
  chart_indicators: IndicatorConfig[]
  warnings: string[]
  risk_audit?: RiskAudit
  execution?: ExecutionModelConfig
  execution_stats?: ExecutionStats
  live_slippage_applied?: boolean
  equity: EquityPoint[]
  metrics: Metrics
  benchmark: Metrics
  trades: BacktestTrade[]
  tearsheet?: TearSheet
}

export interface AxisRange {
  key: string
  start: number
  stop: number
  step: number
}

export interface GridRequest extends BacktestRequest {
  x: AxisRange
  y?: AxisRange
  objective: string
  min_trades: number
}

export interface Axis {
  key: string
  label: string
  values: number[]
}

export type CellMetrics = Pick<
  Metrics,
  'total_return_pct' | 'cagr_pct' | 'mdd_pct' | 'sharpe' | 'sortino' | 'calmar' | 'win_rate_pct' | 'profit_factor'
> & { trades: number }

export type GridCell =
  | { invalid: string }
  | { params: Record<string, number>; metrics: CellMetrics; score: N; eligible: boolean; neighbors: number; neighbor_avg: N }

export interface GridPick {
  x: number
  y: number
  params: Record<string, number>
  metrics: CellMetrics
  score: number
  neighbor_avg: N
}

interface RunContext {
  market: Market
  symbol: string
  strategy: string
  capital: number
  currency: string
  period: { start: number; end: number }
  warnings: string[]
  elapsed_sec?: number
}

export interface OptimizeResult extends RunContext {
  x: Axis
  y: Axis | null
  objective: string
  min_trades: number
  cells: (GridCell | null)[][]
  best: GridPick | null
  robust: GridPick | null
  benchmark: Metrics
}

export interface WalkForwardWindow {
  is_start: number
  is_end: number
  oos_start: number
  oos_end: number
  params: Record<string, number> | null
  is_score: N
  is_cagr_pct: N
  oos: Pick<Metrics, 'total_return_pct' | 'cagr_pct' | 'mdd_pct' | 'sharpe'> & { trades: number } | null
}

export interface WalkForwardRequest extends GridRequest {
  is_years: number
  oos_months: number
  mode: 'rolling' | 'anchored'
}

export interface WalkForwardResult extends RunContext {
  x: Axis
  y: Axis | null
  objective: string
  is_years: number
  oos_months: number
  mode: 'rolling' | 'anchored'
  windows: WalkForwardWindow[]
  equity: EquityPoint[]
  metrics: Metrics
  benchmark: Metrics
  trades: BacktestTrade[]
  efficiency: N
  mean_is_cagr_pct: N
  cpcv?: CpcvReport
}

type Pcts = { p5: number; p25: number; p50: number; p75: number; p95: number }

export interface MonteCarloRequest extends BacktestRequest {
  runs: number
  method: 'bootstrap' | 'shuffle'
}

export interface MonteCarloResult extends RunContext {
  params: Record<string, number>
  backtest_metrics: Metrics
  runs: number
  method: 'bootstrap' | 'shuffle'
  trades: number
  final_return_pct: Pcts
  cagr_pct: { [K in keyof Pcts]: number | null }
  mdd_pct: Pcts
  prob_loss_pct: number
  prob_mdd_worse_pct: number
  original: { final_return_pct: number; mdd_pct: number; final_rank_pct: number; mdd_rank_pct: number; path: number[] }
  path_index: number[]
  bands: Record<keyof Pcts, number[]>
  hist_final: { edges: number[]; counts: number[] }
  hist_mdd: { edges: number[]; counts: number[] }
}

export type RebalanceMode = 'monthly' | 'quarterly' | 'yearly' | 'drift'
export type PortfolioRole = 'offensive' | 'defensive' | 'canary' | 'core'

export interface PortfolioAsset {
  symbol: string
  name?: string
  role: PortfolioRole
  weight: number
}

export interface PortfolioModelMeta {
  id: string
  name: string
  theory: string
  summary: string
  description: string
  guide?: StrategyGuide
  uses_roles: boolean
  allowed_roles?: PortfolioRole[]
  uses_weights: boolean
  default_rebalance: RebalanceMode
  params: StrategyParam[]
  presets: Record<Market, PortfolioAsset[]>
}

export interface PortfolioRebalanceEntry {
  time: number
  date: string
  reason: string
  trades: number
  turnover_pct: number
  weights: Record<string, number>
}

export interface PortfolioBacktestRequest {
  market: Market
  model: string
  assets: PortfolioAsset[]
  params: Record<string, number>
  rebalance: RebalanceMode
  drift_pct: number
  buy_only?: boolean
  period: Period
  capital: number
  commission_pct: number
  tax_pct: number
  slippage_pct: number
}

export interface PortfolioBacktestResult {
  market: Market
  model: string
  assets: PortfolioAsset[]
  params: Record<string, number>
  rebalance: RebalanceMode
  drift_pct: number
  buy_only?: boolean
  capital: number
  currency: string
  period: { start: number; end: number }
  warnings: string[]
  risk_audit?: RiskAudit
  execution?: ExecutionModelConfig
  execution_stats?: ExecutionStats
  live_slippage_applied?: boolean
  equity: EquityPoint[]
  metrics: Metrics & { rebalances: number }
  benchmark: Metrics
  rebalances: PortfolioRebalanceEntry[]
  current_weights: Record<string, number>
  latest_prices?: Record<string, number>
  discrete_allocation?: DiscreteAllocationResult
  tearsheet?: TearSheet
}

export interface ScreenerPresetMeta {
  id: string
  name: string
  theory: string
  summary: string
  description: string
  guide?: StrategyGuide
  needs_fundamentals: boolean
  kr_only: boolean
  uses_strategy: boolean
  recommended_strategy: string
  recommended_portfolio: string
}

export interface ScreenerUniverseMeta {
  id: string
  name: string
  description: string
  count: number
  is_etf: boolean
}

export interface ScreenerPresetsResponse {
  presets: ScreenerPresetMeta[]
  universes: Record<Market, ScreenerUniverseMeta[]>
  daily_strategies: { id: string; name: string; category: StrategyCategory }[]
}

export interface ScreenerRunRequest {
  market: Market
  preset: string
  universe: string
  symbols?: string | string[]
  strategy?: string
  exclude_warnings?: boolean
  strict_only?: boolean
  top_n?: number
}

export interface ScreenerRow {
  rank: number
  symbol: string
  name: string
  price: number
  change_1d_pct: N
  ret_1m_pct: N
  ret_3m_pct: N
  ret_6m_pct: N
  ret_12m_pct: N
  vol_60d_pct: N
  rsi2: N
  ibs: N
  above_ma200: boolean
  near_52w_pct: N
  vol_ratio_20d: N
  per: N
  pbr: N
  roe: N
  dividend_yield: N
  market_cap: N
  flow_5d_for?: N
  flow_5d_inst?: N
  flow_20d_for?: N
  flow_20d_inst?: N
  foreign_delta_pct?: N
  fit_return_pct?: N
  fit_cagr_pct?: N
  fit_mdd_pct?: N
  fit_sharpe?: N
  fit_win_rate?: N
  fit_trades?: number
  warnings: string[]
  matched?: boolean
  match_label?: string
  score: number
  reasons: string[]
}

export interface ScreenerResult {
  market: Market
  currency: string
  preset: string
  universe: string
  strategy: string
  recommended_portfolio: string
  scanned: number
  passed: number
  matched_count?: number
  skipped: number
  excluded_warnings: string[]
  data_source?: string
  fundamentals_source: string | null
  elapsed_sec: number
  notices: string[]
  items: ScreenerRow[]
}

export interface RotationBacktestResult {
  market: Market
  preset: string
  universe: string
  top_n: number
  hold_buffer: number
  cadence: 'weekly' | 'biweekly' | 'monthly'
  capital: number
  currency: string
  period: { start: number; end: number }
  equity: EquityPoint[]
  metrics: Metrics & { rebalances: number }
  benchmark: Metrics
  rebalances: PortfolioRebalanceEntry[]
  current_weights: Record<string, number>
  latest_prices?: Record<string, number>
  discrete_allocation?: DiscreteAllocationResult
  tearsheet?: TearSheet
}

export type ArenaCategory = 'all' | 'swing' | 'daytrade' | 'daily'
export type ArenaSortKey =
  | 'sharpe'
  | 'total_return_pct'
  | 'cagr_pct'
  | 'mdd_pct'
  | 'calmar'
  | 'sortino'
  | 'win_rate_pct'
  | 'profit_factor'

export interface ArenaCurvePoint {
  time: number
  date: string
  return_pct: number
}

export interface ArenaRow {
  rank: number
  strategy: string
  name: string
  category: StrategyCategory
  timeframe: Interval
  theory: string
  summary: string
  params: Record<string, number>
  metrics?: Metrics
  benchmark?: Metrics
  risk_audit?: {
    verdict: 'PASS' | 'CAUTION' | 'FAIL'
    grade: 'KEEP' | 'CAUTION' | 'KILL'
    grade_label: string
    passed: number
    warned: number
    failed: number
    summary: string
  }
  curve?: ArenaCurvePoint[]
  error: string | null
}

export interface ArenaRequest {
  market: Market
  symbol: string
  period: Period
  category?: ArenaCategory
  sort_by?: ArenaSortKey
  risk?: RiskRules
  market_timing?: MarketTimingRules
  capital: number
  commission_pct: number
  tax_pct: number
  slippage_pct: number
}

export interface ArenaResult {
  market: Market
  symbol: string
  category: ArenaCategory
  period_code: Period
  period: { start: number; end: number } | null
  capital: number
  currency: string
  risk?: RiskRules
  market_timing?: MarketTimingRules
  elapsed_sec: number
  total: number
  completed: number
  failed_runs: number
  summary: { keep: number; caution: number; kill: number }
  sort_by: ArenaSortKey
  benchmark: Metrics
  benchmark_curve: ArenaCurvePoint[]
  items: ArenaRow[]
}

export interface FactorMeta {
  id: string
  group: 'extractor' | 'alpha'
  name: string
  badge: string
  summary: string
  description: string
  default_horizons: number[]
  warmup_bars: number
}

export interface FactorCatalogResponse {
  factors: FactorMeta[]
  universes: Record<Market, ScreenerUniverseMeta[]>
  default_horizons: number[]
  pit_note: string
}

export interface FactorQuintileRow {
  quintile: number
  label: string
  avg_return_pct: number
  cum_return_pct: number
  win_rate_pct: number
  samples: number
}

export interface FactorIcPoint {
  date: string
  ic: number | null
  rank_ic: number | null
  cum_rank_ic: number
  spread_pct: number
  n: number
}

export interface FactorHorizonReport {
  horizon_days: number
  eval_dates: number
  mean_ic: number
  std_ic: number
  icir: number
  ic_positive_pct: number
  mean_rank_ic: number
  std_rank_ic: number
  rank_icir: number
  rank_ic_tstat: number
  rank_ic_positive_pct: number
  long_short_spread_pct: number
  monotonicity: number
  top_quintile_turnover_pct: number
  quintiles: FactorQuintileRow[]
  ic_series: FactorIcPoint[]
}

export interface FactorValidationRequest {
  market: Market
  factor: string
  universe: string
  symbols?: string | string[]
  period?: '1y' | '3y' | '5y'
  horizons?: number[]
  rebalance_step?: number
}

export interface FactorValidationResult {
  market: Market
  universe: string
  period: string
  data_source: string
  elapsed_sec: number
  rebalance_step_days: number
  symbols_used: number
  date_range: { start: string | null; end: string | null }
  eval_dates: number
  primary_horizon_days: number
  factor: {
    id: string
    group: 'extractor' | 'alpha'
    name: string
    badge: string
    summary: string
    description: string
  }
  verdict: {
    grade: 'STRONG' | 'MODERATE' | 'WEAK' | 'INVERSE'
    label: string
    summary_ko: string
  }
  horizons: FactorHorizonReport[]
  latest_snapshot: {
    date: string
    top5: { symbol: string; name: string; score: number; price: number }[]
    bottom5: { symbol: string; name: string; score: number; price: number }[]
  }
}

export type CustomOperandKind =
  | 'close'
  | 'open'
  | 'high'
  | 'low'
  | 'volume'
  | 'sma'
  | 'ema'
  | 'rsi'
  | 'bb_upper'
  | 'bb_lower'
  | 'highest'
  | 'lowest'
  | 'vol_sma'
  | 'ibs'
  | 'macd'
  | 'macd_signal'
  | 'ret_pct'
  | 'const'

export type CustomCompareOp = 'gt' | 'gte' | 'lt' | 'lte' | 'cross_above' | 'cross_below'
export type CustomLogicOp = 'and' | 'or'

export interface CustomOperand {
  kind: CustomOperandKind
  period?: number
  value?: number
  mult?: number
}

export interface CustomRuleCondition {
  left: CustomOperand
  op: CustomCompareOp
  right: CustomOperand
}

export interface CustomStrategyDef {
  name: string
  description: string
  entry_logic: CustomLogicOp
  entry_rules: CustomRuleCondition[]
  exit_logic: CustomLogicOp
  exit_rules: CustomRuleCondition[]
}

export interface SavedCustomStrategy {
  id: string
  strategy_id: string
  definition: CustomStrategyDef
  summary_ko: string
  created_at: string | null
  updated_at: string | null
}

export interface CustomOperandMeta {
  kind: CustomOperandKind
  label: string
  uses_period: boolean
  default_period?: number
  uses_value: boolean
  default_value?: number
  uses_mult: boolean
  default_mult?: number
  hint: string
}

export interface CustomOperatorMeta {
  op: CustomCompareOp
  label: string
}

export interface CustomStrategyTemplate {
  id: string
  badge: string
  definition: CustomStrategyDef
}

export interface CustomStrategiesResponse {
  items: SavedCustomStrategy[]
  operands: CustomOperandMeta[]
  operators: CustomOperatorMeta[]
  templates: CustomStrategyTemplate[]
}

export interface CustomBacktestRequest {
  market: Market
  symbol: string
  period: Period
  definition?: CustomStrategyDef
  strategy_id?: string
  capital?: number
  commission_pct?: number
  tax_pct?: number
  slippage_pct?: number
  risk?: RiskRules
  market_timing?: MarketTimingRules
  execution?: ExecutionModelConfig
}

export const quantApi = {
  strategies: () => api<{ items: StrategyMeta[]; objectives: Record<string, string> }>('/quant/strategies'),
  optimize: (req: GridRequest) => api<OptimizeResult>('/quant/optimize', { method: 'POST', json: req }),
  walkforward: (req: WalkForwardRequest) => api<WalkForwardResult>('/quant/walkforward', { method: 'POST', json: req }),
  montecarlo: (req: MonteCarloRequest) => api<MonteCarloResult>('/quant/montecarlo', { method: 'POST', json: req }),
  defaults: (market: Market) => api<CostDefaults>(`/quant/defaults?market=${market}`),
  backtest: (req: BacktestRequest) => api<BacktestResult>('/quant/backtest', { method: 'POST', json: req }),
  arena: (req: ArenaRequest) => api<ArenaResult>('/quant/arena', { method: 'POST', json: req }),
  tearsheet: (req: { equity: { time?: number; date?: string; equity?: number; value?: number; benchmark?: number }[]; benchmark?: number[] }) =>
    api<TearSheet>('/quant/tearsheet', { method: 'POST', json: req }),
  portfolioModels: () => api<{ items: PortfolioModelMeta[]; rebalance_modes: Record<RebalanceMode, string> }>('/quant/portfolio/models'),
  portfolioBacktest: (req: PortfolioBacktestRequest) => api<PortfolioBacktestResult>('/quant/portfolio/backtest', { method: 'POST', json: req }),
  portfolioAllocate: (req: {
    market: Market
    capital: number
    weights: Record<string, number>
    prices?: Record<string, number>
    names?: Record<string, string>
    commission_pct?: number
    slippage_pct?: number
  }) => api<DiscreteAllocationResult>('/quant/portfolio/allocate', { method: 'POST', json: req }),
  cpcv: (req: GridRequest & { n_groups?: number; k_test?: number; purge_bars?: number; embargo_bars?: number }) =>
    api<{ cpcv: CpcvReport; elapsed_sec: number }>('/quant/cpcv', { method: 'POST', json: req }),
  screenerPresets: () => api<ScreenerPresetsResponse>('/quant/screener/presets'),
  screenerRun: (req: ScreenerRunRequest) => api<ScreenerResult>('/quant/screener/run', { method: 'POST', json: req }),
  screenerRotationBacktest: (req: {
    market: Market
    preset: string
    universe: string
    symbols?: string | string[]
    top_n?: number
    hold_buffer?: number
    cadence?: 'weekly' | 'biweekly' | 'monthly'
    period?: '1y' | '3y' | '5y'
  }) => api<RotationBacktestResult>('/quant/screener/rotation-backtest', { method: 'POST', json: req }),
  factorCatalog: () => api<FactorCatalogResponse>('/quant/factors/catalog'),
  factorValidate: (req: FactorValidationRequest) => api<FactorValidationResult>('/quant/factors/validate', { method: 'POST', json: req }),
  customStrategies: () => api<CustomStrategiesResponse>('/quant/custom-strategies'),
  createCustomStrategy: (definition: CustomStrategyDef) =>
    api<SavedCustomStrategy>('/quant/custom-strategies', { method: 'POST', json: { definition } }),
  updateCustomStrategy: (id: string, definition: CustomStrategyDef) =>
    api<SavedCustomStrategy>(`/quant/custom-strategies/${encodeURIComponent(id)}`, {
      method: 'PUT',
      json: { definition },
    }),
  deleteCustomStrategy: (id: string) =>
    api<{ ok: boolean; id: string }>(`/quant/custom-strategies/${encodeURIComponent(id)}`, {
      method: 'DELETE',
    }),
  backtestCustomStrategy: (req: CustomBacktestRequest) =>
    api<BacktestResult & { custom_name?: string; summary_ko?: string }>('/quant/custom-strategies/backtest', {
      method: 'POST',
      json: req,
    }),
}
