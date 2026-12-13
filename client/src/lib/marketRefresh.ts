import type { Tick } from '../api/market'
import type { Market, Quote, WatchQuote } from '../api/types'
import type { StreamState } from '../hooks/useRealtime'
import { tradeMillis } from './marketStream'

export const QUOTE_REFRESH_OPTIONS = [10_000, 20_000, 30_000, 60_000, 0] as const
export type RefreshMs = (typeof QUOTE_REFRESH_OPTIONS)[number]

/** Moderate default cadence so lists/headers stay fresh without overloading broker rate limits. */
export const DEFAULT_QUOTE_REFRESH_MS: RefreshMs = 20_000
export const REFRESH_PREF_KEY = 'mt.dashboard.refreshMs'
export const WS_TICK_FRESH_MS = 10_000
export const DASHBOARD_RETURN_STALE_MS = 8_000
export const SELECTED_OPEN_FALLBACK_MS = 3_000
export const SELECTED_CLOSED_FALLBACK_MS = 15_000

export function loadRefreshPref(storage?: Pick<Storage, 'getItem'> | null): RefreshMs {
  try {
    const store = storage ?? (typeof localStorage !== 'undefined' ? localStorage : null)
    const item = store?.getItem(REFRESH_PREF_KEY)
    if (item === null || item === undefined || item === '') return DEFAULT_QUOTE_REFRESH_MS
    const raw = Number(item)
    if ((QUOTE_REFRESH_OPTIONS as readonly number[]).includes(raw)) return raw as RefreshMs
  } catch {
    // ignore storage errors
  }
  return DEFAULT_QUOTE_REFRESH_MS
}

export function nextRefreshPref(cur: RefreshMs): RefreshMs {
  const idx = QUOTE_REFRESH_OPTIONS.indexOf(cur)
  return QUOTE_REFRESH_OPTIONS[(idx + 1) % QUOTE_REFRESH_OPTIONS.length]
}

/** Top header summary (KOSPI/KOSDAQ + session status) refresh cadence. */
export function computeOverviewIntervalMs(opts: {
  onDashboard: boolean
  anyMarketOpen: boolean
}): number {
  if (opts.onDashboard) {
    return opts.anyMarketOpen ? 30_000 : 60_000
  }
  return opts.anyMarketOpen ? 60_000 : 120_000
}

/** Watchlist & bot-stock list refresh cadence (active vs opposite market, foreground vs other tabs). */
export function computeListQuotesIntervalMs(opts: {
  onDashboard: boolean
  isActiveMarket: boolean
  marketOpen: boolean
  userRefreshMs: RefreshMs
}): number {
  if (opts.userRefreshMs <= 0) return 0
  if (opts.onDashboard && opts.isActiveMarket) {
    return opts.userRefreshMs
  }
  if (opts.onDashboard && !opts.isActiveMarket) {
    return Math.max(opts.userRefreshMs, opts.marketOpen ? 60_000 : 120_000)
  }
  if (!opts.onDashboard && opts.isActiveMarket) {
    return Math.max(opts.userRefreshMs, opts.marketOpen ? 45_000 : 90_000)
  }
  return Math.max(opts.userRefreshMs, opts.marketOpen ? 90_000 : 180_000)
}

/**
 * Real-time fallback polling cadence for the single currently selected chart symbol.
 * Returns 0 when WebSocket trade ticks are actively streaming so we avoid redundant REST calls.
 */
export function computeSelectedQuoteFallbackMs(opts: {
  marketOpen: boolean
  streamState: StreamState
  lastTickAt: number | null
  now?: number
}): number {
  const now = opts.now ?? Date.now()
  if (opts.streamState === 'connected' && opts.lastTickAt !== null && now - opts.lastTickAt < WS_TICK_FRESH_MS) {
    return 0
  }
  return opts.marketOpen ? SELECTED_OPEN_FALLBACK_MS : SELECTED_CLOSED_FALLBACK_MS
}

export function isStale(updatedAt: number | null, maxAgeMs: number, now = Date.now()): boolean {
  if (updatedAt === null) return true
  return now - updatedAt >= maxAgeMs
}

/** Return symbols from a comma-separated key that have not been fetched into `quotes` yet. */
export function findMissingQuoteSymbols(
  symbolsCsv: string,
  quotes: Readonly<Record<string, WatchQuote>>,
): string[] {
  if (!symbolsCsv) return []
  const missing: string[] = []
  for (const part of symbolsCsv.split(',')) {
    const sym = part.trim().toUpperCase()
    if (sym && quotes[sym] === undefined) {
      missing.push(sym)
    }
  }
  return missing
}

/** Never let a delayed poll roll the displayed trade back or re-time an old quote. */
export function superseded(prev: WatchQuote | undefined, next: WatchQuote, start: number): boolean {
  if (!prev || prev.error || prev.provider && next.provider && prev.provider !== next.provider) return false
  if ((prev.receivedAt ?? 0) > start) return true
  return prev.time != null && next.time != null && prev.time > next.time
}

/** Immediately seed the chart header quote from the already-fetched watchlist row (zero blank flash). */
export function seedQuoteFromWatch(
  market: Market,
  symbol: string,
  row: WatchQuote | undefined,
  nowMs = Date.now(),
): Quote | null {
  if (!row || row.error || row.price === undefined || !Number.isFinite(row.price) || row.price <= 0 ||
    row.symbol !== symbol || (row.market && row.market !== market) ||
    (row.currency && row.currency !== (market === 'KR' ? 'KRW' : 'USD'))) return null
  return {
    market,
    symbol,
    provider: row.provider,
    receivedAt: row.receivedAt,
    reported_time: row.reported_time,
    name: row.name,
    price: row.price,
    change: row.change ?? 0,
    change_pct: row.change_pct ?? 0,
    currency: row.currency ?? (market === 'KR' ? 'KRW' : 'USD'),
    time: row.time ?? Math.floor(nowMs / 1000),
    open: row.open,
    high: row.high,
    low: row.low,
    prev_close: row.prev_close,
  }
}

/**
 * Overlay a live WebSocket trade tick onto the selected symbol's quote.
 * Works even before `base` or `prev_close` has arrived so ticks are never dropped.
 */
export function mergeRealtimeTick(
  base: Quote | null,
  tick: Tick | undefined,
  market?: Market,
  symbol?: string,
  nowMs = Date.now(),
): Quote | null {
  if (base && ((market && market !== base.market) || (symbol && symbol !== base.symbol))) return null
  if (!tick || !Number.isFinite(tick.price) || tick.price <= 0) return base
  const currency = (market ?? base?.market) === 'KR' ? 'KRW' : 'USD'
  if (tick.currency !== currency) return base
  const eventMs = tradeMillis(tick.timestamp)
  const time = Math.floor((eventMs ?? nowMs) / 1000)
  const reported_time = eventMs === null ? undefined : time
  if (base && ((eventMs !== null && time < base.time) || (base.receivedAt && nowMs < base.receivedAt))) return base
  const px = tick.price
  if (!base) {
    if (!market || !symbol) return null
    return {
      market,
      symbol,
      price: px,
      change: 0,
      change_pct: 0,
      currency, time, reported_time, receivedAt: nowMs,
    }
  }
  const prev = base.prev_close && base.prev_close > 0 ? base.prev_close : null
  return {
    ...base,
    time, reported_time, receivedAt: nowMs,
    price: px,
    change: prev ? px - prev : 0,
    change_pct: prev ? (px / prev - 1) * 100 : 0,
    high: base.high !== undefined ? Math.max(base.high, px) : undefined,
    low: base.low !== undefined ? Math.min(base.low, px) : undefined,
  }
}

/** Format trade tick timestamps cleanly for both ISO strings (Toss) and HHMMSS strings (Kiwoom). */
export function formatTickTime(raw: string | undefined | null): string {
  const s = (raw ?? '').trim()
  if (!s) return '-'
  if (/^\d{6}$/.test(s)) {
    return `${s.slice(0, 2)}:${s.slice(2, 4)}:${s.slice(4, 6)}`
  }
  const d = new Date(s)
  if (!Number.isNaN(d.getTime())) {
    return d.toLocaleTimeString('en-GB', { hour12: false })
  }
  return s
}

const PAUSE_BG_CODES = new Set([
  'toss_credentials_required',
  'kiwoom_credentials_required',
  'requires_toss',
  'unauthorized',
])

export function shouldPauseBackgroundOnError(err: unknown): boolean {
  if (!err || typeof err !== 'object') return false
  const e = err as { code?: unknown; status?: unknown }
  if (typeof e.code === 'string' && PAUSE_BG_CODES.has(e.code)) return true
  if (typeof e.status === 'number' && (e.status === 401 || e.status === 403 || e.status === 409 || e.status === 501)) {
    return true
  }
  return false
}
