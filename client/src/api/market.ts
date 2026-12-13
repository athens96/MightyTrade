import { api } from './client'
import type { Candle, Instrument, Interval, Market, Quote, WatchItem, WatchQuote } from './types'

export interface IndexQuote { symbol: string; price: number; change: number; change_pct: number }
export interface SessionStatus {
  open: boolean
  session: string | null
  label: string
  until?: string
  next?: { session: string; label: string; at: string } | null
}
export interface StockWarning { type: string; label: string; level: 'warning' | 'serious' | 'critical'; start?: string; end?: string }
export interface FlowRecord { date: string; individual: number | null; foreigner: number | null; institution: number | null; foreign_holding_pct: number | null }
export interface BookLevel { price: number; volume: number }
export interface OrderBook { timestamp?: string | null; currency: string; asks: BookLevel[]; bids: BookLevel[] }
export interface Tick { price: number; volume: number; timestamp: string; currency: string }

export interface MarketRegime {
  market: Market
  benchmark: string
  benchmark_name?: string
  regime: 'bull' | 'caution' | 'bear'
  label: string
  close: number | null
  ma_short: number
  ma_long: number
  ma_short_val: number | null
  ma_long_val: number | null
}

export interface MacroIndicator {
  id: string
  name: string
  symbol: string
  value: number | null
  change_pct: number | null
  change_bp?: number | null
  as_of?: string | null
  stale?: boolean
  unit: string
  help: string
}

export interface MacroSnapshot {
  source: string
  updated_at: string
  temperature: 'calm' | 'neutral' | 'caution' | 'fear' | 'unknown'
  temperature_label: string
  summary: string
  indicators: MacroIndicator[]
}

export interface StockResearch {
  market: Market
  symbol: string
  source: string
  sources?: { news: string; fundamentals: string; calendar: string }
  market_date?: string
  fundamentals_at?: string | null
  updated_at: string
  earnings: {
    date_source?: string
    date_updated_at?: string | null
    date_stale?: boolean
    next_earnings_date: string | null
    days_until_earnings: number | null
    ex_dividend_date: string | null
    revenue_growth_pct: number | null
    eps_growth_pct: number | null
    per: number | null
    pbr: number | null
    roe: number | null
    dividend_yield_pct: number | null
    market_cap: number | null
    roe_estimated?: boolean
    year_high?: number | null
    year_low?: number | null
    target_mean?: number | null
    target_date?: string | null
    analyst_count?: number | null
  }
  news: {
    title: string
    publisher: string
    link: string
    published_at: string | null
  }[]
  macro: MacroSnapshot
  cache: {
    cached_bars_1d: number
    latest_date: string | null
  }
}

export interface OhlcvCacheStats {
  total_bars: number
  total_series: number
  by_interval: Record<string, { symbols: number; bars: number }>
}

export const marketApi = {
  overview: () => api<{ indices: IndexQuote[]; status: Record<'KR' | 'US', SessionStatus> }>('/market/overview', { cache: 'no-store' }),
  regimes: () => api<{ KR: MarketRegime; US: MarketRegime }>('/market/regimes', { cache: 'no-store' }),
  macro: (signal?: AbortSignal) => api<MacroSnapshot>('/market/macro', { cache: 'no-store', signal }),
  research: (market: Market, symbol: string, signal?: AbortSignal) =>
    api<StockResearch>(`/market/research?${new URLSearchParams({ market, symbol })}`, { cache: 'no-store', signal }),
  cacheStats: () => api<OhlcvCacheStats>('/market/cache/stats', { cache: 'no-store' }),
  warnings: (market: Market, symbol: string) =>
    api<{ items: StockWarning[] }>(`/market/warnings?${new URLSearchParams({ market, symbol })}`),
  investorFlow: (symbol: string, count = 20, signal?: AbortSignal) =>
    api<{ records: FlowRecord[] }>(`/market/investor-flow?${new URLSearchParams({ symbol, count: String(count) })}`, { signal }),
  orderbook: (market: Market, symbol: string) =>
    api<{ orderbook: OrderBook; trades: Tick[] }>(`/market/orderbook?${new URLSearchParams({ market, symbol })}`, { cache: 'no-store' }),
  candles: (market: Market, symbol: string, interval: Interval, limit = 200) =>
    api<{ candles: Candle[]; provider: string }>(
      `/market/candles?${new URLSearchParams({ market, symbol, interval, limit: String(limit) })}`,
      { cache: 'no-store' },
    ),
  /** Batch quotes for the watchlist; failed symbols come back with `error` instead of a price. */
  quotes: (market: Market, symbols: string[]) =>
    api<{ items: WatchQuote[] }>(`/market/quotes?${new URLSearchParams({ market, symbols: symbols.join(',') })}`, { cache: 'no-store' }),
  quote: (market: Market, symbol: string) =>
    api<{ quote: Quote }>(`/market/quote?${new URLSearchParams({ market, symbol })}`, { cache: 'no-store' }),
  search: (market: Market, q: string) =>
    api<{ items: Instrument[] }>(`/market/search?${new URLSearchParams({ market, q })}`),
  watchlist: () => api<{ items: WatchItem[] }>('/users/me/watchlist'),
  saveWatchlist: (items: WatchItem[]) =>
    api<{ items: WatchItem[] }>('/users/me/watchlist', { method: 'PUT', json: { items } }),
}
