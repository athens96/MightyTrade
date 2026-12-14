import { api } from './client'
import type { MarketTimingRules, PortfolioAsset, RebalanceMode, RiskRules, ScreenerUniverseMeta, TearSheet } from './quant'
import type { Interval, Market } from './types'

export type BotKind = 'single' | 'multi_daytrade' | 'rebalance' | 'rotation' | 'dca' | 'webhook' | 'scalp'
export type BotCategory = 'swing' | 'daytrade' | 'rebalance' | 'rotation' | 'dca' | 'webhook' | 'scalp'
export type RotationCadence = 'weekly' | 'biweekly' | 'monthly'
export type DcaCadence = 'daily' | 'weekly' | 'biweekly' | 'monthly'
export type ScalpSource = 'kiwoom_condition' | 'watchlist' | 'extractor'
export type ExtractMode = 'daily' | 'once' | 'intraday'

export interface ExtractorMeta {
  id: string
  name: string
  badge: string
  kind: 'manual' | 'watchlist' | 'kiwoom' | 'algorithmic'
  summary: string
  description: string
  uses_universe: boolean
  kr_only: boolean
  recommended_strategies: string[]
}

export interface ExtractedStock {
  symbol: string
  name: string
  price: number
  change_pct: number
  gap_pct?: number | null
  vol_ratio?: number | null
  atr_pct?: number | null
  rsi2?: number | null
  ibs?: number | null
  noise_ratio?: number | null
  strength_hint?: number | null
  score: number
  qualified: boolean
  reason: string
  tags: string[]
}

export interface ExtractorPreviewResponse {
  market: Market
  extractor: string
  extractor_name: string
  universe: string
  count: number
  items: ExtractedStock[]
}

export interface MultiDaytradeCandidate {
  symbol: string
  name: string
  price: number
  change_pct: number
  score: number
  extract_reason: string
  tags: string[]
  signal: 'buy' | 'sell' | 'watch' | 'skip'
  signal_reason: string
  qualified: boolean
  reject_reason: string | null
  held: boolean
  today_open?: number | null
  trigger_price?: number | null
  distance_pct?: number | null
  applied_k?: number | null
  noise_ratio?: number | null
}

export interface ScalpCandidate {
  symbol: string
  name: string
  price: number
  change_pct: number
  strength?: number | null
  spread_pct?: number | null
  bid_ask_ratio?: number | null
  vwap?: number | null
  above_vwap?: boolean
  qualified: boolean
  reject_reason: string | null
  score: number
  extract_reason?: string
  tags?: string[]
  signal?: 'buy' | 'sell' | 'watch' | 'skip'
  signal_reason?: string
  held?: boolean
  today_open?: number | null
  trigger_price?: number | null
  distance_pct?: number | null
  applied_k?: number | null
  noise_ratio?: number | null
}

export interface DcaStats {
  steps: number
  total_invested: number
  last_dca_date: string | null
  smart_avg_price: number | null
  regular_avg_price: number | null
  saved_pct: number | null
}

export interface BotTrade {
  symbol?: string
  entry_date: string
  entry_price: number
  qty: number
  entry_reason: string
  exit_date: string | null
  exit_price: number | null
  exit_reason: string
  pnl: number | null
  return_pct: number | null
}

export interface BotRebalanceLog {
  date: string
  reason: string
  trades: number
  weights: Record<string, number>
}

export type BotMode = 'paper' | 'semi' | 'live'
export type BotFunding = 'real' | 'virtual'

export interface PendingApprovalOrder {
  symbol: string
  side: 'BUY' | 'SELL'
  kind: string
  qty: number
  signal_price: number
  price_trigger?: { direction: 'market' } | { direction: 'at_or_above' | 'at_or_below'; level: number } | null
  signal_expires_at?: string | null
  level: number | null
  reason: string
  text: string
}

export interface PendingApproval {
  id: string
  date: string
  created_at: string
  expires_at: string
  intraday_step?: number | null
  reason: string
  orders: PendingApprovalOrder[]
}

export interface GuardRules {
  max_drawdown_pct?: number
  max_consecutive_losses?: number
  cooldown_days?: number
  daily_loss_limit_pct?: number
  avoid_earnings_days?: number
  stoploss_window_hours?: number
  stoploss_limit_count?: number
  stoploss_lock_hours?: number
  symbol_cooldown_hours?: number
  low_profit_min_trades?: number
  low_profit_min_pct?: number
  low_profit_lock_hours?: number
}

export interface BotLedgerSnapshot {
  funding: BotFunding
  has_history: boolean
  last_run_date: string | null
  equity_now: number
  invested_now: number
  cash: number
  pnl_now: number
  return_pct: number | null
  held_count: number
  position: { qty: number; entry_price: number; entry_date: string | null }
  positions?: Record<string, { qty: number; entry_price: number; peak_price?: number; name?: string }>
  last_price: number | null
  last_prices?: Record<string, number>
  equity: { date: string; value: number }[]
  trades: BotTrade[]
  rebalances: BotRebalanceLog[]
}

export interface Bot {
  id: string
  kind: BotKind
  category: BotCategory
  timeframe: Interval
  name: string
  market: Market
  symbol: string
  strategy?: string
  custom_strategy_name?: string
  model?: string
  assets?: PortfolioAsset[]
  preset?: string
  universe?: string
  custom_symbols?: string[]
  top_n?: number
  hold_buffer?: number
  exclude_warnings?: boolean
  rebalance?: RebalanceMode | RotationCadence | DcaCadence
  drift_pct?: number
  buy_only?: boolean
  weekday?: number
  base_amount?: number
  smart_scale?: boolean
  dip_mult?: number
  peak_mult?: number
  webhook_secret_hint?: string
  source?: ScalpSource
  extractor?: string
  extract_mode?: ExtractMode
  locked_symbols?: string[]
  locked_at?: string | null
  daily_locked_date?: string | null
  daily_locked_symbols?: string[]
  symbol_names?: Record<string, string>
  use_noise_k?: boolean
  scan_limit?: number
  condition_seq?: string
  condition_name?: string
  min_strength?: number
  min_gain_pct?: number
  max_gain_pct?: number
  above_vwap?: boolean
  take_profit_pct?: number
  stop_loss_pct?: number
  trailing_stop_pct?: number
  max_positions?: number
  max_trades_per_day?: number
  entry_window_mins?: number
  params: Record<string, number>
  risk?: RiskRules
  guard?: GuardRules
  market_timing?: MarketTimingRules
  capital: number
  mode: BotMode
  funding?: BotFunding
  enabled: boolean
  created_at: string
  updated_at: string
  ledgers?: {
    real: BotLedgerSnapshot
    virtual: BotLedgerSnapshot
  }
  state: {
    position: { qty: number; entry_price: number; entry_date: string | null }
    positions?: Record<string, { qty: number; entry_price: number; peak_price?: number; name?: string }>
    target_weights?: Record<string, number>
    selected_picks?: { symbol: string; name: string; rank: number; score: number }[]
    last_candidates?: ScalpCandidate[]
    last_extract_at?: string | null
    stopped_today_date?: string | null
    stopped_today?: string[]
    today_trades_count?: number
    last_prices?: Record<string, number>
    last_rebalance_date?: string | null
    rebalances?: BotRebalanceLog[]
    pending: { side: string; symbol?: string; kind?: string; level?: number; active_date?: string; date?: string }[]
    pending_approval?: PendingApproval | null
    last_run_date: string | null
    last_price: number | null
    trades: BotTrade[]
    equity: { date: string; value: number }[]
    tripped?: { at: string; date: string; reason: string } | null
    cooldown_until?: string | null
    dca_stats?: DcaStats
    cash?: number
    equity_now?: number
    invested_now?: number
    pnl_now?: number
  }
}

export interface BotEvent {
  id: string
  at: string
  kind: string
  level: 'info' | 'warn' | 'error'
  message: string
  mode: BotMode
}

export interface Evaluation {
  date: string
  bar_date: string
  due?: boolean
  reason?: string | null
  position: { qty: number; entry_price: number }
  cash: number
  today_open: number | null
  last: number
  current_weights?: Record<string, number>
  target_weights?: Record<string, number>
  extract_mode?: ExtractMode
  locked_symbols?: string[]
  daily_locked_date?: string | null
  daily_locked_symbols?: string[]
  bot?: Bot
  candidates?: ScalpCandidate[]
  orders: { side: string; kind: string; symbol?: string; text: string }[]
  planned_orders?: { side: string; kind: string; symbol?: string; text: string }[]
}

export interface BotInput {
  kind?: BotKind
  name?: string
  market: Market
  symbol?: string
  strategy?: string
  model?: string
  assets?: PortfolioAsset[]
  preset?: string
  universe?: string
  custom_symbols?: string[] | string
  top_n?: number
  hold_buffer?: number
  exclude_warnings?: boolean
  rebalance?: RebalanceMode | RotationCadence | DcaCadence
  drift_pct?: number
  buy_only?: boolean
  weekday?: number
  base_amount?: number
  smart_scale?: boolean
  dip_mult?: number
  peak_mult?: number
  webhook_secret_hint?: string
  source?: ScalpSource
  extractor?: string
  extract_mode?: ExtractMode
  locked_symbols?: string[]
  locked_at?: string | null
  daily_locked_date?: string | null
  daily_locked_symbols?: string[]
  symbol_names?: Record<string, string>
  use_noise_k?: boolean
  scan_limit?: number
  condition_seq?: string
  condition_name?: string
  min_strength?: number
  min_gain_pct?: number
  max_gain_pct?: number
  above_vwap?: boolean
  take_profit_pct?: number
  stop_loss_pct?: number
  trailing_stop_pct?: number
  max_positions?: number
  max_trades_per_day?: number
  entry_window_mins?: number
  params?: Record<string, number>
  risk?: RiskRules
  guard?: GuardRules
  market_timing?: MarketTimingRules
  capital: number
}

export interface LedgerMarketSummary {
  bots: number
  enabled: number
  capital: number
  equity: number
  invested: number
  pnl: number
  return_pct: number
}

export interface LedgerGroupSummary {
  bots: number
  enabled: number
  live_bots?: number
  semi_bots?: number
  paper_bots?: number
  pending_approvals?: number
  tripped?: number
  capital_krw: number
  equity_krw: number
  invested_krw: number
  cash_krw?: number
  pnl_krw: number
  return_pct: number
  kr_share_pct: number
  us_share_pct: number
  by_market: Record<Market, LedgerMarketSummary>
}

export interface OverviewDuplicateSymbol {
  market: Market
  symbol: string
  live_conflict: boolean
  bots: { id: string; name: string; mode: BotMode; enabled: boolean; category: BotCategory }[]
}

export interface OverviewScheduleItem {
  bot_id: string
  name: string
  market: Market
  category: BotCategory
  mode: BotMode
  enabled: boolean
  schedule: string
  last_run_date: string | null
  pending_approval_orders: number
  tripped: boolean
}

export interface OverviewScorecardItem {
  bot_id: string
  name: string
  market: Market
  category: BotCategory
  mode: BotMode
  enabled: boolean
  paper_return_pct: number | null
  paper_trades: number
  paper_win_rate_pct: number | null
  live_return_pct: number | null
  live_trades: number
  live_win_rate_pct: number | null
  return_gap_pct: number | null
  fills_count: number
  avg_slippage_bps: number | null
}

export interface OverviewEquityPoint {
  date: string
  capital_krw: number
  equity_krw: number
  pnl_krw: number
  return_pct: number
}

export interface OverviewSheetHolding {
  symbol: string
  name: string
  qty: number
  entry_price: number
  last_price: number
  market_value: number
  return_pct: number | null
}

export interface OverviewSheetRow {
  bot_id: string
  name: string
  market: Market
  kind: BotKind
  category: BotCategory
  mode: BotMode
  funding: BotFunding
  enabled: boolean
  capital: number
  capital_krw: number
  invested: number
  invested_krw: number
  cash: number
  cash_krw: number
  equity: number
  equity_krw: number
  pnl: number
  pnl_krw: number
  return_pct: number | null
  held_count: number
  held_qty: number
  held_summary: string
  holdings: OverviewSheetHolding[]
  trades: number
  win_rate_pct: number | null
  last_run_date: string | null
  has_run: boolean
  pending_approval_orders: number
  tripped: boolean
}

export interface ExposureGuardConfig {
  enabled: boolean
  enforce_paper: boolean
  max_symbol_krw: number
  max_symbol_usd: number
  max_symbol_weight_pct: number
  max_total_invested_krw: number
  max_total_invested_usd: number
  max_concurrent_symbols: number
  max_sector_weight_pct: number
}

export interface ExposureSymbolRow {
  symbol: string
  sector: string
  exposure: number
  weight_pct: number
  bots: string[]
  bot_count: number
  at_limit: boolean
}

export interface ExposureSectorRow {
  sector: string
  exposure: number
  weight_pct: number
  at_limit: boolean
}

export interface ExposureScopeSnapshot {
  market: Market
  currency: 'KRW' | 'USD'
  funding: BotFunding
  bots_count: number
  total_capital: number
  total_invested: number
  held_symbols_count: number
  max_total_invested: number
  total_utilization_pct: number | null
  symbols: ExposureSymbolRow[]
  sectors: ExposureSectorRow[]
}

export interface ExposureGuardOverview {
  config: ExposureGuardConfig
  real: { KR: ExposureScopeSnapshot; US: ExposureScopeSnapshot }
  virtual: { KR: ExposureScopeSnapshot; US: ExposureScopeSnapshot }
}

export interface AutotradeOverview {
  total_bots: number
  enabled_bots: number
  pending_approvals_count: number
  tripped_count: number
  usd_krw_ref: number
  paper: LedgerGroupSummary
  live: LedgerGroupSummary
  live_series?: OverviewEquityPoint[]
  paper_series?: OverviewEquityPoint[]
  sheets?: {
    real: OverviewSheetRow[]
    virtual: OverviewSheetRow[]
  }
  combined_equity: { date: string; paper_return_pct: number | null; live_return_pct: number | null }[]
  duplicate_symbols: OverviewDuplicateSymbol[]
  upcoming: OverviewScheduleItem[]
  execution: {
    total_fills: number
    avg_slippage_bps: number | null
    items: OverviewScorecardItem[]
  }
  exposure_guard?: ExposureGuardOverview
}

export interface EntryTimingLeg {
  mean_pct: number | null
  worst_pct: number | null
  trades: number
  wins: number
  before_30: number
  forced: number
}

export interface EntryTimingStats {
  included_days: number
  early_days: number
  symbol_days: number
  no_trade_days: number
  better_days: number
  worse_days: number
  equal_days: number
  baseline: EntryTimingLeg
  delayed: EntryTimingLeg
  delta_pp: number | null
}

export type TimingGap = 'not_closed' | 'calendar' | 'strategy' | 'costs' | 'history' | 'missing' | 'invalid' | 'unavailable'

export interface EntryTimingDay {
  date: string
  open: number
  close: number
  observed_at: number
  status: 'collecting' | 'processing' | 'complete' | 'incomplete' | 'late' | 'no_candidates'
  expected: number
  matched: number
  symbols: string[]
  missing: { symbol: string; reason: TimingGap | null }[]
  costs: { commission_pct: number; slippage_pct: number; tax_pct: number }
  result: EntryTimingStats | null
}

export interface EntryTimingReport {
  days: EntryTimingDay[]
  summary: EntryTimingStats
  wait_minutes: number
  first_decision_minutes: number
  other_settings_days: number
  retention: number
  flatten_minutes: number
  feed_configured: boolean
}

export const autotradeApi = {
  status: () => api<{ halted: boolean; scheduler: { running: boolean; last_tick: string | null; error: string | null } }>('/autotrade/status'),
  overview: () => api<AutotradeOverview>('/autotrade/overview'),
  exposureGuard: () => api<ExposureGuardOverview>('/autotrade/exposure-guard'),
  updateExposureGuard: (cfg: ExposureGuardConfig) =>
    api<ExposureGuardOverview>('/autotrade/exposure-guard', { method: 'PUT', json: cfg }),
  extractors: () => api<{ extractors: ExtractorMeta[]; universes: Record<Market, ScreenerUniverseMeta[]> }>('/autotrade/extractors'),
  previewExtractor: (body: {
    market: Market
    extractor: string
    universe?: string
    custom_symbols?: string[] | string
    condition_seq?: string
    limit?: number
  }) => api<ExtractorPreviewResponse>('/autotrade/extractors/preview', { method: 'POST', json: body }),
  halt: () => api<{ halted: boolean; cancelled: number }>('/autotrade/halt', { method: 'POST' }),
  resume: (otp_code: string) => api<{ halted: boolean }>('/autotrade/resume', { method: 'POST', json: { otp_code } }),
  bots: () => api<{ items: Bot[] }>('/autotrade/bots'),
  bot: (id: string) => api<{ bot: Bot; events: BotEvent[] }>(`/autotrade/bots/${id}`),
  entryComparison: (id: string, signal?: AbortSignal) =>
    api<EntryTimingReport>(`/autotrade/bots/${id}/entry-comparison`, { signal }),
  tearsheet: (id: string, funding: 'real' | 'virtual' | 'active' = 'active') =>
    api<{ bot_id: string; funding: 'real' | 'virtual'; points: number; tearsheet: TearSheet }>(
      `/autotrade/bots/${id}/tearsheet?funding=${funding}`,
    ),
  create: (b: BotInput) => api<{ bot: Bot }>('/autotrade/bots', { method: 'POST', json: b }),
  update: (id: string, b: Partial<BotInput>) => api<{ bot: Bot }>(`/autotrade/bots/${id}`, { method: 'PUT', json: b }),
  remove: (id: string) => api<{ ok: true }>(`/autotrade/bots/${id}`, { method: 'DELETE' }),
  enable: (id: string) => api<{ bot: Bot }>(`/autotrade/bots/${id}/enable`, { method: 'POST' }),
  disable: (id: string) => api<{ bot: Bot }>(`/autotrade/bots/${id}/disable`, { method: 'POST' }),
  mode: (id: string, mode: BotMode, otp_code?: string) =>
    api<{ bot: Bot }>(`/autotrade/bots/${id}/mode`, { method: 'POST', json: { mode, otp_code } }),
  approve: (id: string, approval_id: string, otp_code?: string) =>
    api<{ result: { sent: number }; bot: Bot }>(`/autotrade/bots/${id}/approve`, { method: 'POST', json: { approval_id, otp_code } }),
  skip: (id: string, approval_id: string) => api<{ bot: Bot }>(`/autotrade/bots/${id}/skip`, { method: 'POST', json: { approval_id } }),
  webhookSecret: (id: string, rotate = false) =>
    api<{ secret: string; bot: Bot }>(`/autotrade/bots/${id}/webhook-secret`, { method: 'POST', json: { rotate } }),
  sendTestWebhook: (id: string, secret: string, action: 'buy' | 'sell' | 'exit') =>
    api<{ ok: boolean; mode?: string; qty?: number; skipped?: string }>(`/autotrade/webhook/${id}`, {
      method: 'POST',
      json: { secret, action, reason: '화면 모의 신호 테스트' },
    }),
  evaluate: (id: string) => api<Evaluation>(`/autotrade/bots/${id}/evaluate`, { method: 'POST' }),
  refreshCandidates: (id: string) =>
    api<{ bot: Bot; evaluation: Evaluation }>(`/autotrade/bots/${id}/refresh-candidates`, { method: 'POST' }),
  run: (id: string) => api<{ result: unknown; bot: Bot }>(`/autotrade/bots/${id}/run`, { method: 'POST' }),
  reset: (id: string) => api<{ bot: Bot }>(`/autotrade/bots/${id}/reset`, { method: 'POST' }),
}

export const PREFILL_KEY = 'mt.bot.prefill'
