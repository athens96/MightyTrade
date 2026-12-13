import type { Holding } from '../api/account'

export type Currency = 'KRW' | 'USD'
interface Line { symbol: string; name: string; amount: number; estimated: boolean }
export interface Exposure {
  currency: Currency
  total: number
  positions: (Line & { weight: number })[]
  estimated: number
}

function summarize(currency: Currency, lines: Map<string, Line>): Exposure {
  const sorted = Array.from(lines.values()).sort((a, b) => b.amount - a.amount || a.symbol.localeCompare(b.symbol))
  const total = sorted.reduce((n, p) => n + p.amount, 0)
  const positions = sorted.map(p => ({ ...p, weight: 100 * p.amount / total }))
  return { currency, total, positions, estimated: positions.filter(p => p.estimated).length }
}

/** Long stock value before costs. Never convert or combine currencies without an FX source. */
export function exposure(holdings: Holding[]) {
  const groups = { KRW: new Map<string, Line>(), USD: new Map<string, Line>() }
  let omitted = 0
  for (const h of holdings) {
    if (h.quantity === 0) continue
    const { symbol, currency, name } = h
    const reported = h.marketValue.amount
    const amount = reported ?? (h.lastPrice ?? 0) * h.quantity
    if (!currency || !symbol || !(h.quantity > 0) || !Number.isFinite(amount) || amount <= 0 || amount > Number.MAX_SAFE_INTEGER) {
      omitted++
      continue
    }
    const group = groups[currency]
    const prev = group.get(symbol)
    group.set(symbol, { symbol, name: prev?.name ?? name, amount: (prev?.amount ?? 0) + amount,
      estimated: reported == null || !!prev?.estimated })
  }
  return { KRW: summarize('KRW', groups.KRW), USD: summarize('USD', groups.USD), omitted }
}

export function reprice(portfolio: Exposure, symbol: string | null, shock: number) {
  const { total, positions } = portfolio
  if (!Number.isFinite(shock) || shock < -100 || shock > 100 || !Number.isFinite(total) || total <= 0) return null
  const target = symbol == null ? total : positions.find(p => p.symbol === symbol)?.amount
  if (!target) return null
  const change = target * (shock / 100)
  return { change, after: total + change, percent: 100 * change / total }
}
