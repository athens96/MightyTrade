import type { BookLevel, BookSnapshot, OrderBook, Tick } from '../api/market'
import type { Candle, Interval, Market, Quote } from '../api/types'

const currency = (market: Market) => market === 'KR' ? 'KRW' : 'USD'
const isRecord = (value: unknown): value is Record<string, unknown> => value !== null && typeof value === 'object'
const isLevel = (v: unknown): v is BookLevel =>
  isRecord(v) && typeof v.price === 'number' && Number.isFinite(v.price) && v.price > 0
    && typeof v.volume === 'number' && Number.isFinite(v.volume) && v.volume >= 0

function matches(v: unknown, market: Market, symbol: string): v is Record<string, unknown> {
  // Kiwoom routes by topic and can omit all three fields.
  return isRecord(v) && (v.currency == null || v.currency === currency(market))
    && (v.market == null || v.market === market) && (v.symbol == null || v.symbol === symbol)
}

export function tradeMillis(timestamp?: string | null): number | null {
  if (!timestamp || !/^\d{4}-\d\d-\d\dT.*(?:Z|[+-]\d\d:\d\d)$/i.test(timestamp)) return null
  const ms = Date.parse(timestamp)
  return Number.isFinite(ms) ? ms : null
}

export function parseTick(v: unknown, market: Market, symbol: string): Tick | null {
  if (!matches(v, market, symbol) || !isLevel(v) || v.volume <= 0 || typeof v.timestamp !== 'string') return null
  if (tradeMillis(v.timestamp) === null && !/^(?:[01]\d|2[0-3])[0-5]\d[0-5]\d$/.test(v.timestamp)) return null
  return { price: v.price, volume: v.volume, currency: currency(market), timestamp: v.timestamp }
}

export function parseBook(v: unknown, market: Market, symbol: string): OrderBook | null {
  if (!matches(v, market, symbol) || !Array.isArray(v.asks) || !Array.isArray(v.bids)
    || v.asks.length > 100 || v.bids.length > 100 || !v.asks.every(isLevel) || !v.bids.every(isLevel)) return null
  return {
    currency: currency(market),
    timestamp: typeof v.timestamp === 'string' ? v.timestamp : null,
    asks: [...v.asks].sort((a, b) => a.price - b.price),
    bids: [...v.bids].sort((a, b) => b.price - a.price),
  }
}

export function parseSnapshot(v: unknown, market: Market, symbol: string):
  { book: OrderBook; ticks: Tick[]; provider: BookSnapshot['provider'] } | null {
  if (!isRecord(v) || v.market !== market || v.symbol !== symbol
    || (v.provider !== 'kiwoom' && v.provider !== 'toss' && v.provider !== 'mock')) return null
  const book = parseBook(v.orderbook, market, symbol)
  if (!book) return null
  const trades = v.provider !== 'mock' && Array.isArray(v.trades) ? v.trades : []
  const ticks = trades.slice(0, 60).map(t => parseTick(t, market, symbol)).filter((t): t is Tick => !!t)
  return { book, ticks, provider: v.provider }
}

const marketDate = (timeZone: string) => new Intl.DateTimeFormat('en-CA', { year: 'numeric', month: '2-digit', day: '2-digit', timeZone })
const dates = { KR: marketDate('Asia/Seoul'), US: marketDate('America/New_York') }

export function exchangeDay(market: Market, ms: number): string {
  const parts = dates[market].formatToParts(ms)
  return ['year', 'month', 'day'].map(k => parts.find(p => p.type === k)?.value).join('-')
}

const periods = { '1m': 60, '5m': 300, '15m': 900, '1h': 3600 }

/** Daily/weekly bars carry the market date as a UTC midnight label. Intraday bars carry actual start times. */
export function applyCurrentPrice(candles: Candle[], quote: Quote | null, interval: Interval, provider?: string): Candle[] {
  const last = candles[candles.length - 1]
  if (!last || !quote || !(quote.price > 0) || !Number.isFinite(quote.price)
    || !Number.isSafeInteger(quote.time) || quote.time <= 0 || quote.time >= 1e11
    || (provider && provider !== quote.provider)) return candles
  if (interval === '1d' || interval === '1w') {
    const date = new Date(exchangeDay(quote.market, quote.time * 1000) + 'T00:00:00Z')
    if (interval === '1w') date.setUTCDate(date.getUTCDate() - (date.getUTCDay() + 6) % 7)
    if (last.time !== date.getTime() / 1000) return candles
  } else if (quote.time < last.time || quote.time >= last.time + periods[interval]) return candles

  const px = quote.price
  if (last.close === px && last.high >= px && last.low <= px) return candles
  return [...candles.slice(0, -1), { ...last, close: px, high: Math.max(last.high, px), low: Math.min(last.low, px) }]
}
