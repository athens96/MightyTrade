import { api } from './client'
import type { Market } from './types'

type FeedSource = 'sec' | 'dart' | 'treasury' | 'bls'
export type FeedError = 'not_configured' | 'not_found' | 'busy' | 'unavailable' | 'rate_limited'
export type Feed<T> =
  | { status: FeedError; source: FeedSource; received_at: null; data: null }
  | { status: 'mock'; source: 'mock'; received_at: string; data: T }
  | { status: 'ready' | 'stale'; source: FeedSource; received_at: string; data: T }

export interface Filing {
  filed: string
  kind: string
  title: string
  details: string
  amended: boolean
  url: string | null
}

export interface Annual {
  period_end: string
  filed: string | null
  url: string | null
  revenue: number | null
  operating_income: number | null
  net_income: number | null
  operating_cash_flow: number | null
  assets: number | null
  liabilities: number | null
  equity: number | null
}

export interface Statement {
  currency: 'KRW' | 'USD'
  basis: string
  periods: Annual[]
}

export interface YieldPoint {
  term: string
  rate: number | null
  previous: number | null
  comparison: number | null
  change_bp: number | null
}

export interface YieldCurve {
  date: string
  previous_date: string | null
  comparison_date: string | null
  points: YieldPoint[]
  spread_10y_2y_bp: number | null
  spread_10y_3m_bp: number | null
  partial: boolean
}

function invalid(): never {
  throw new Error('공식 자료의 형식이나 종목이 일치하지 않습니다. 잠시 후 다시 확인하세요.')
}

function record(value: unknown): Record<string, unknown> {
  if (!value || typeof value !== 'object' || Array.isArray(value)) invalid()
  return Object.fromEntries(Object.entries(value))
}

function str(value: unknown): string {
  if (typeof value !== 'string') invalid()
  return value
}

function bool(value: unknown): boolean {
  if (typeof value !== 'boolean') invalid()
  return value
}

function numberOrNull(value: unknown): number | null {
  if (value === null) return null
  if (typeof value !== 'number' || !Number.isFinite(value)) invalid()
  return value
}

function day(value: unknown): string {
  const input = str(value)
  const time = Date.parse(input)
  if (!/^\d{4}-\d{2}-\d{2}$/.test(input) || !Number.isFinite(time)
    || new Date(time).toISOString().slice(0, 10) !== input) invalid()
  return input
}

const optionalDay = (value: unknown) => value === null ? null : day(value)

function sourceFor(market: Market) {
  return market === 'KR' ? 'dart' : 'sec'
}

export function officialUrl(value: unknown, market: Market): string | null {
  if (typeof value !== 'string') return null
  try {
    const url = new URL(value)
    if (url.protocol !== 'https:' || url.username || url.password || url.port) return null
    const host = market === 'KR' ? 'dart.fss.or.kr' : 'www.sec.gov'
    return url.hostname === host ? url.href : null
  } catch {
    return null
  }
}

function feed<T>(row: Record<string, unknown>, expected: FeedSource, parse: (data: unknown) => T): Feed<T> {
  const { status, source, received_at } = row
  if (source !== expected && !(status === 'mock' && source === 'mock')) invalid()
  if (status === 'unavailable' || status === 'rate_limited' || status === 'not_configured' || status === 'not_found' || status === 'busy') {
    if (row.data !== null || received_at !== null) invalid()
    return { status, source: expected, received_at: null, data: null }
  }
  if (typeof received_at !== 'string' || !Number.isFinite(Date.parse(received_at))) invalid()
  if (status === 'mock' && source === 'mock') {
    return { status, source, received_at, data: parse(row.data) }
  }
  if (status !== 'ready' && status !== 'stale') invalid()
  return { status, source: expected, received_at, data: parse(row.data) }
}

interface Company {
  market: Market
  symbol: string
}

function companyFeed<T>(value: unknown, company: Company, parse: (data: unknown) => T) {
  const row = record(value)
  if (row.market !== company.market || row.symbol !== company.symbol) invalid()
  const searchUrl = officialUrl(row.search_url, company.market)
  return { ...feed(row, sourceFor(company.market), parse), searchUrl }
}

export function parseFilings(value: unknown, company: Company) {
  return companyFeed(value, company, (data): Filing[] => {
    if (!Array.isArray(data) || data.length > 40) invalid()
    return data.map((item: unknown) => {
      const row = record(item)
      return {
        filed: day(row.filed), kind: str(row.kind), title: str(row.title),
        details: str(row.details), amended: bool(row.amended), url: officialUrl(row.url, company.market),
      }
    })
  })
}

export function parseFinancials(value: unknown, company: Company) {
  return companyFeed(value, company, (data): Statement | null => {
    if (data === null) return null
    const { basis, currency, periods } = record(data)
    const expected = company.market === 'KR' ? 'KRW' : 'USD'
    if (currency !== expected || !Array.isArray(periods) || periods.length > 3) invalid()
    return {
      currency: expected,
      basis: str(basis),
      periods: periods.map((item: unknown): Annual => {
        const v = record(item)
        return {
          period_end: day(v.period_end), filed: optionalDay(v.filed), url: officialUrl(v.url, company.market),
          revenue: numberOrNull(v.revenue), operating_income: numberOrNull(v.operating_income),
          net_income: numberOrNull(v.net_income), operating_cash_flow: numberOrNull(v.operating_cash_flow),
          assets: numberOrNull(v.assets), liabilities: numberOrNull(v.liabilities), equity: numberOrNull(v.equity),
        }
      }),
    }
  })
}

export function parseCurve(value: unknown) {
  return feed(record(value), 'treasury', (data): YieldCurve => {
    const row = record(data)
    if (!Array.isArray(row.points) || row.points.length < 2 || row.points.length > 32) invalid()
    return {
      date: day(row.date), previous_date: optionalDay(row.previous_date), comparison_date: optionalDay(row.comparison_date),
      spread_10y_2y_bp: numberOrNull(row.spread_10y_2y_bp), spread_10y_3m_bp: numberOrNull(row.spread_10y_3m_bp),
      partial: bool(row.partial),
      points: row.points.map((item: unknown): YieldPoint => {
        const point = record(item)
        return { term: str(point.term), rate: numberOrNull(point.rate), previous: numberOrNull(point.previous),
          comparison: numberOrNull(point.comparison), change_bp: numberOrNull(point.change_bp) }
      }),
    }
  })
}

export const economicIds = ['CUUR0000SA0', 'CUUR0000SA0L1E', 'LNS14000000', 'CES0000000001'] as const
export type EconomicId = typeof economicIds[number]
export interface EconomicMonth { month: string; raw: number | null; value: number | null; preliminary: boolean; noted: boolean }
export interface EconomicSeries { id: EconomicId; months: EconomicMonth[] }

export function parseEconomy(value: unknown) {
  return feed(record(value), 'bls', data => {
    const { series } = record(data)
    if (!Array.isArray(series) || !series.length || series.length > economicIds.length) invalid()
    const seen = new Set<EconomicId>()
    return { series: series.map((item: unknown): EconomicSeries => {
      const row = record(item)
      const id = economicIds.find(code => code === row.id)
      if (!id || seen.has(id) || !Array.isArray(row.months) || row.months.length !== 13) invalid()
      seen.add(id)
      let previous: number | undefined
      const months = row.months.map((v: unknown): EconomicMonth => {
        const p = record(v)
        const month = str(p.month)
        const date = new Date(day(month + '-01'))
        const key = date.getUTCFullYear() * 12 + date.getUTCMonth()
        if (previous !== undefined && key !== previous + 1) invalid()
        previous = key
        const raw = numberOrNull(p.raw)
        const n = numberOrNull(p.value)
        if (raw === null && n !== null) invalid()
        if (id === 'LNS14000000' && (raw !== n || n !== null && (n < 0 || n > 100))) invalid()
        if (id === 'CES0000000001' && n !== null && !Number.isSafeInteger(n)) invalid()
        return { month, raw, value: n, preliminary: bool(p.preliminary), noted: bool(p.noted) }
      })
      return { id, months }
    }) }
  })
}

function companyRequest(path: 'filings' | 'financials', { market, symbol }: Company, signal: AbortSignal) {
  return api<unknown>(`/market/${path}?${new URLSearchParams({ market, symbol })}`, { signal, cache: 'no-store' })
}

export const officialApi = {
  filings: async (company: Company, signal: AbortSignal) =>
    parseFilings(await companyRequest('filings', company, signal), company),
  financials: async (company: Company, signal: AbortSignal) =>
    parseFinancials(await companyRequest('financials', company, signal), company),
  economy: async (signal: AbortSignal) =>
    parseEconomy(await api<unknown>('/market/economy', { cache: 'no-store', signal })),
  treasury: async (signal: AbortSignal) =>
    parseCurve(await api<unknown>('/market/treasury', { cache: 'no-store', signal })),
}
