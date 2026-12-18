import type { Holding } from '../api/account'
import type { Bot } from '../api/autotrade'
import type { Market } from '../api/types'
import { realBotHoldings } from './botFunding'
import { stockKey } from './marketDesk'

const positive = (n: number | null): n is number => n !== null && n > 0 && Number.isFinite(n)
const amount = (n: number) => positive(n) && n <= Number.MAX_SAFE_INTEGER ? n : null

function performance(cost: number | null, value: number | null) {
  if (cost == null || value == null) return { pnl: null, rate: null }
  const delta = value - cost
  const pnl = Math.abs(delta) <= Number.EPSILON * Math.max(cost, value) * 4 ? 0 : delta
  const rate = pnl / cost * 100
  return { pnl, rate: Number.isFinite(rate) ? rate : null }
}

/** The broker owns the quantity. Bot records only annotate a matching market and symbol. */
export function livePositions(items: readonly Holding[], bots: readonly Bot[]) {
  const links = realBotHoldings(bots)
  const lots = new Map<string, Holding[]>()
  for (const item of items) {
    if (!positive(item.quantity)) continue
    const key = item.currency + ':' + item.symbol
    const group = lots.get(key) ?? []
    group.push(item)
    lots.set(key, group)
  }

  return Array.from(lots, ([key, group]) => {
    const { symbol, name, currency, lastPrice } = group[0]
    const market: Market | null = currency === 'KRW' ? 'KR' : currency === 'USD' ? 'US' : null
    const quantity = group.reduce((sum, h) => sum + h.quantity, 0)
    const cost = market && group.every(h => positive(h.averagePurchasePrice))
      ? amount(group.reduce((sum, h) => sum + h.quantity * h.averagePurchasePrice!, 0)) : null
    const avg = cost == null ? null : cost / quantity
    const price = market && positive(lastPrice) && group.every(h => h.lastPrice === lastPrice) ? lastPrice : null
    const value = price === null ? null : amount(quantity * price)
    const matches = market ? links.get(stockKey({ market, symbol })) : undefined
    return { key, symbol, name, market, quantity, avg, price, cost, value, ...performance(cost, value), bots: matches ?? [] }
  })
}

export type LivePosition = ReturnType<typeof livePositions>[number]

export function positionTotals(rows: readonly LivePosition[], market: Market) {
  const selected = rows.filter(row => row.market === market)
  const priced = selected.filter(row => row.cost !== null && row.value !== null && row.rate !== null)
  const cost = amount(priced.reduce((sum, row) => sum + row.cost!, 0))
  const value = amount(priced.reduce((sum, row) => sum + row.value!, 0))
  return { market, count: selected.length, priced: priced.length, cost, value, ...performance(cost, value) }
}

export function outcomeOf(row: LivePosition) {
  return row.rate === null ? 'unknown' : row.rate > 0 ? 'gain' : row.rate < 0 ? 'loss' : 'flat'
}

export interface PositionFilters {
  market?: Market
  query?: string
  botsOnly?: boolean
  outcome?: ReturnType<typeof outcomeOf>
  sort?: 'highest' | 'lowest' | 'name'
}

const compact = (s: string) => s.toUpperCase().replace(/\s+/g, '')

export function selectPositions(rows: readonly LivePosition[], opts: PositionFilters) {
  const query = compact(opts.query ?? '')
  return rows.filter(row => {
    if (opts.market && row.market !== opts.market) return false
    if (opts.botsOnly && !row.bots.length) return false
    if (opts.outcome && outcomeOf(row) !== opts.outcome) return false
    return !query || [row.name, row.symbol, ...row.bots.map(b => b.name)].some(s => compact(s).includes(query))
  }).sort((a, b) => {
    if (opts.sort !== 'name') {
      if ((a.rate === null) !== (b.rate === null)) return a.rate === null ? 1 : -1
      if (a.rate !== null && b.rate !== null && a.rate !== b.rate) {
        return opts.sort === 'lowest' ? a.rate - b.rate : b.rate - a.rate
      }
    }
    return a.name.localeCompare(b.name, 'ko') || a.key.localeCompare(b.key)
  })
}
