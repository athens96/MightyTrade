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
export interface BookSnapshot {
  provider: 'toss' | 'kiwoom' | 'mock'
  market: Market
  symbol: string
  orderbook: OrderBook
  trades: Tick[]
  trades_available: boolean
}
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
  news_stale?: boolean
  news_updated_at?: string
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

export interface NewsFeed {
  market: Market
  symbol: string | null
  source: string
  stale: boolean
  updated_at: string
  news: StockResearch['news']
}

function validNews(items: NewsFeed['news']) {
  return Array.isArray(items) && items.every(n => n && typeof n.title === 'string' && n.title.trim()
    && typeof n.link === 'string' && typeof n.publisher === 'string'
    && (n.published_at === null || typeof n.published_at === 'string'))
}

export interface OhlcvCacheStats {
  total_bars: number
  total_series: number
  by_interval: Record<string, { symbols: number; bars: number }>
}

function matches(row: { market?: Market; symbol: string } | null, market: Market, symbol: string) {
  return row?.market === market && row.symbol === symbol.trim().toUpperCase()
}

const knownFeed = (name: string) => name === 'mock' || name === 'toss' || name === 'kiwoom'
const unixTime = (n?: number) => n != null && Number.isSafeInteger(n) && n > 0 && n < 1e11

function validCandle(row: Candle, i: number, candles: Candle[]) {
  return !!row && unixTime(row.time) && (!i || row.time > candles[i - 1].time)
    && [row.open, row.high, row.low, row.close, row.volume].every(Number.isFinite)
    && row.low > 0 && row.low <= Math.min(row.open, row.close) && row.high >= Math.max(row.open, row.close)
    && row.volume >= 0
}

function usableQuote(q: WatchQuote, market: Market, symbol: string): boolean {
  return matches(q, market, symbol) && !q.error && q.currency === (market === 'KR' ? 'KRW' : 'USD')
    && q.price != null && Number.isFinite(q.price) && q.price > 0 && unixTime(q.time)
    && (q.reported_time == null || (unixTime(q.reported_time) && q.reported_time === q.time))
}

export const marketApi = {
  overview: () => api<{ indices: IndexQuote[]; status: Record<'KR' | 'US', SessionStatus> }>('/market/overview', { cache: 'no-store' }),
  regimes: () => api<{ KR: MarketRegime; US: MarketRegime }>('/market/regimes', { cache: 'no-store' }),
  macro: (signal?: AbortSignal) => api<MacroSnapshot>('/market/macro', { cache: 'no-store', signal }),
  news: async (market: Market, symbol: string | null, signal?: AbortSignal) => {
    const params = new URLSearchParams({ market })
    if (symbol !== null) params.set('symbol', symbol)
    const data = await api<NewsFeed>(`/market/news?${params}`, { cache: 'no-store', signal })
    if (data?.market !== market || data.symbol !== (symbol?.trim().toUpperCase() ?? null)
      || typeof data.source !== 'string' || typeof data.stale !== 'boolean' || !validNews(data.news)
      || typeof data.updated_at !== 'string' || !Number.isFinite(Date.parse(data.updated_at))) {
      throw new Error('요청한 시장과 종목의 뉴스를 확인할 수 없습니다.')
    }
    return data
  },
  research: async (market: Market, symbol: string, signal?: AbortSignal) => {
    const data = await api<StockResearch>(`/market/research?${new URLSearchParams({ market, symbol })}`, { cache: 'no-store', signal })
    if (!matches(data, market, symbol) || !data.earnings || !validNews(data.news)) {
      throw new Error('종목과 기업 정보가 일치하지 않아 표시를 보류했습니다.')
    }
    return data
  },
  cacheStats: () => api<OhlcvCacheStats>('/market/cache/stats', { cache: 'no-store' }),
  warnings: (market: Market, symbol: string, signal?: AbortSignal) =>
    api<{ items: StockWarning[] }>(`/market/warnings?${new URLSearchParams({ market, symbol })}`, { signal }),
  investorFlow: (symbol: string, count = 20, signal?: AbortSignal) =>
    api<{ records: FlowRecord[] }>(`/market/investor-flow?${new URLSearchParams({ symbol, count: String(count) })}`, { signal }),
  orderbook: (market: Market, symbol: string, signal?: AbortSignal) =>
    api<BookSnapshot>(`/market/orderbook?${new URLSearchParams({ market, symbol })}`, { cache: 'no-store', signal }),
  candles: async (market: Market, symbol: string, interval: Interval, limit = 200, signal?: AbortSignal) => {
    const data = await api<{ market: Market; symbol: string; interval: Interval; candles: Candle[]; provider: string }>(
      `/market/candles?${new URLSearchParams({ market, symbol, interval, limit: String(limit) })}`,
      { cache: 'no-store', signal },
    )
    if (!matches(data, market, symbol) || data.interval !== interval || !knownFeed(data.provider)
      || !Array.isArray(data.candles) || !data.candles.every(validCandle)) {
      throw new Error('종목, 조회 주기 또는 차트 가격을 확인할 수 없습니다.')
    }
    return data
  },
  /** Batch quotes for the watchlist; failed symbols come back with `error` instead of a price. */
  quotes: async (market: Market, symbols: string[]) => {
    const { items, provider } = await api<{ items: WatchQuote[]; provider: string }>(
      `/market/quotes?${new URLSearchParams({ market, symbols: symbols.join(',') })}`, { cache: 'no-store' },
    )
    if (!Array.isArray(items) || !knownFeed(provider)) throw new Error('종목 목록의 시세 출처를 확인할 수 없습니다.')
    const received = new Map<string, WatchQuote | null>()
    for (const q of items) {
      if (q?.symbol) received.set(q.symbol, received.has(q.symbol) ? null : q)
    }
    return {
      provider,
      items: symbols.map((symbol): WatchQuote => {
        const q = received.get(symbol)
        return q && usableQuote(q, market, symbol) ? q : { symbol, error: q?.error || 'invalid_quote' }
      }),
    }
  },
  quote: async (market: Market, symbol: string, signal?: AbortSignal) => {
    const result = await api<{ quote: Quote; provider: string }>(`/market/quote?${new URLSearchParams({ market, symbol })}`, { cache: 'no-store', signal })
    if (!knownFeed(result.provider) || !usableQuote(result.quote, market, symbol)) throw new Error('현재가의 종목, 통화 또는 가격을 확인할 수 없습니다.')
    return { quote: { ...result.quote, provider: result.provider, receivedAt: Date.now() } }
  },
  search: (market: Market, q: string, signal?: AbortSignal) =>
    api<{ items: Instrument[] }>(`/market/search?${new URLSearchParams({ market, q })}`, { signal }),
  watchlist: () => api<{ items: WatchItem[] }>('/users/me/watchlist'),
  saveWatchlist: (items: WatchItem[]) =>
    api<{ items: WatchItem[] }>('/users/me/watchlist', { method: 'PUT', json: { items } }),
}
