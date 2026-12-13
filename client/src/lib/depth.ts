import type { BookLevel, OrderBook } from '../api/market'
import type { Side } from '../api/trading'
import { tradeMillis } from './marketStream'

/** Time-only feeds don't identify a trading day. Label those with the local receive time. */
export function bookDelay(now: number, received: number | null, timestamp?: string | null) {
  const source = tradeMillis(timestamp)
  return received == null || Math.abs(now - received) > 30_000
    || (source != null && Math.abs(now - source) > 30_000)
}

function levels(rows: BookLevel[], sign: 1 | -1, limit: number, scale: number) {
  const merged = new Map<number, number>()
  for (const { price, volume } of rows) {
    const ticks = Math.round(price * scale)
    if (!Number.isSafeInteger(ticks) || ticks <= 0 || Math.abs(ticks - price * scale) > 1e-6
      || !Number.isSafeInteger(volume) || volume < 0) return null
    if (volume) merged.set(ticks, (merged.get(ticks) ?? 0) + volume)
  }
  return [...merged].sort(([a], [b]) => sign * (a - b)).slice(0, limit)
    .map(([ticks, volume]) => ({ price: ticks / scale, volume }))
}

export function summarizeBook(book: OrderBook, limit = 10) {
  const scale = book.currency === 'USD' ? 10_000 : 1
  if ((book.currency !== 'USD' && book.currency !== 'KRW') || !Number.isInteger(limit) || limit < 1 || limit > 10) return null
  const asks = levels(book.asks, 1, limit, scale)
  const bids = levels(book.bids, -1, limit, scale)
  if (!asks || !bids) return null
  const askSize = asks.reduce((sum, level) => sum + level.volume, 0)
  const bidSize = bids.reduce((sum, level) => sum + level.volume, 0)
  const total = askSize + bidSize
  if (!total || !Number.isSafeInteger(total)) return null
  const ask = asks[0]?.price
  const bid = bids[0]?.price
  const crossed = !!ask && !!bid && ask < bid
  const spread = !ask || !bid || crossed ? null : (Math.round(ask * scale) - Math.round(bid * scale)) / scale
  return { asks, bids, askSize, bidSize, bidPct: 100 * bidSize / total, scale, crossed, spread,
    spreadPct: spread == null ? null : spread / bid * 100 }
}

export type VisibleBook = NonNullable<ReturnType<typeof summarizeBook>>

/** Whole-share simulation, no extrapolation beyond the levels the user sees. */
export function simulateFill(depth: VisibleBook, side: Side, quantity: number) {
  if (depth.crossed || !Number.isSafeInteger(quantity) || quantity <= 0) return null
  const rows = side === 'BUY' ? depth.asks : depth.bids
  if (!rows.length) return null
  let units = 0
  let worst = 0
  let unfilled = quantity
  for (const { price, volume } of rows) {
    const n = Math.min(unfilled, volume)
    worst = price
    units += Math.round(price * depth.scale) * n
    if (!Number.isSafeInteger(units)) return null
    unfilled -= n
    if (!unfilled) break
  }
  const filled = quantity - unfilled
  const atBest = Math.round(rows[0].price * depth.scale) * filled
  if (!Number.isSafeInteger(atBest)) return null
  return { filled, unfilled, worst, amount: units / depth.scale, average: units / (filled * depth.scale),
    cost: Math.abs(units - atBest) / depth.scale }
}
