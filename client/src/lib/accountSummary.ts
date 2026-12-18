import type { AccountSummary, Holding, KrwUsd } from '../api/account'
import { validSymbol } from './marketDesk'

const obj = (raw: unknown): Record<string, unknown> =>
  raw !== null && typeof raw === 'object' && !Array.isArray(raw) ? raw as Record<string, unknown> : {}
const num = (v: unknown) => typeof v === 'number' && Number.isFinite(v) ? v : null
const pair = (v: unknown): KrwUsd => ({ krw: num(obj(v).krw), usd: num(obj(v).usd) })

function holding(raw: unknown, kiwoom: boolean): Holding {
  const v = obj(raw)
  const qty = num(v.quantity)
  if (typeof v.symbol !== 'string' || !v.symbol.trim() || qty == null) {
    throw new Error('보유 종목의 코드 또는 수량을 읽지 못했습니다. 증권사 잔고를 확인하세요.')
  }
  const mv = obj(v.marketValue)
  const pl = obj(v.profitLoss)
  const day = kiwoom ? {} : obj(v.dailyProfitLoss)
  const currency = v.currency === 'KRW' || v.currency === 'USD' ? v.currency : null
  return {
    symbol: v.symbol.trim().toUpperCase(),
    name: typeof v.name === 'string' && v.name.trim() ? v.name.trim() : v.symbol,
    currency, quantity: qty, lastPrice: num(v.lastPrice), averagePurchasePrice: num(v.averagePurchasePrice),
    marketValue: { amount: num(mv.amount), amountAfterCost: kiwoom ? null : num(mv.amountAfterCost) },
    profitLoss: {
      amount: num(pl.amount), amountAfterCost: kiwoom ? null : num(pl.amountAfterCost),
      ratePct: num(pl.ratePct ?? v.ratePct), rateAfterCostPct: kiwoom ? null : num(pl.rateAfterCostPct ?? v.rateAfterCostPct),
    },
    dailyProfitLoss: { amount: num(day.amount), ratePct: num(day.ratePct) },
  }
}

export function accountSummary(raw: unknown): AccountSummary {
  const data = obj(raw)
  const broker = data.broker === 'toss' || data.broker === 'kiwoom' ? data.broker : undefined
  const h = obj(data.holdings)
  const rows = h.items ?? h.holdings
  if (!Array.isArray(rows)) throw new Error('보유 종목 목록을 확인할 수 없습니다. 잠시 뒤 다시 조회하세요.')
  const kiwoom = broker === 'kiwoom'
  const power = obj(data.buying_power)
  const mv = obj(h.marketValue)
  const pl = obj(h.profitLoss)
  // The Kiwoom adapter currently returns placeholders for daily change and repeats gross values after costs.
  const day = kiwoom ? {} : obj(h.dailyProfitLoss)
  return {
    broker, kiwoom_mock: typeof data.kiwoom_mock === 'boolean' ? data.kiwoom_mock : null,
    holdings: {
      totalPurchaseAmount: pair(h.totalPurchaseAmount),
      marketValue: { amount: pair(mv.amount), amountAfterCost: pair(kiwoom ? null : mv.amountAfterCost) },
      profitLoss: {
        amount: pair(pl.amount), amountAfterCost: pair(kiwoom ? null : pl.amountAfterCost),
        ratePct: num(pl.ratePct), rateAfterCostPct: kiwoom ? null : num(pl.rateAfterCostPct),
      },
      dailyProfitLoss: { amount: pair(day.amount), ratePct: num(day.ratePct) },
      items: rows.map(row => holding(row, kiwoom)),
    },
    buying_power: { KRW: num(power.KRW), USD: num(power.USD) },
  }
}

export function positionsSnapshot(raw: unknown) {
  const data = obj(raw)
  const broker = data.broker
  if ((broker !== 'toss' && broker !== 'kiwoom') ||
      (broker === 'kiwoom' && typeof data.kiwoom_mock !== 'boolean') ||
      (broker === 'toss' && data.kiwoom_mock === true)) {
    throw new Error('실거래 계좌인지 확인할 수 없습니다. 증권사 연결을 확인해 주세요.')
  }
  if (typeof data.as_of !== 'string' || !Number.isFinite(Date.parse(data.as_of))) {
    throw new Error('보유 종목을 조회한 시각을 확인할 수 없습니다.')
  }
  const mock = data.kiwoom_mock === true
  const warnings = Array.isArray(data.warnings) ? data.warnings.filter((w): w is string => typeof w === 'string') : []
  const items = mock ? [] : accountSummary(raw).holdings.items
  return { broker, mock, asOf: data.as_of, items, warnings }
}

export type PositionsSnapshot = ReturnType<typeof positionsSnapshot>

export type OcoHolding = Holding & { lastPrice: number; currency: 'KRW' | 'USD' }

export function canSetOco(summary: AccountSummary | null, row: Holding): row is OcoHolding {
  return summary?.broker === 'toss' && row.currency != null && row.lastPrice != null && row.lastPrice > 0
    && row.quantity >= 1 && validSymbol(row.currency === 'KRW' ? 'KR' : 'US', row.symbol)
}

export function orderRows<T>(r: { items?: T[] }, key: 'orderId' | 'conditionalOrderId' = 'orderId'): T[] {
  if (!Array.isArray(r?.items) || r.items.some(item => {
    const v = obj(item)
    return typeof v[key] !== 'string' || !v[key] || typeof v.symbol !== 'string' || !v.symbol || num(v.quantity) == null
  })) throw new Error('증권사 주문 내역을 확인할 수 없습니다. 잠시 뒤 다시 조회하세요.')
  return r.items
}
