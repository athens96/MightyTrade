import type { Candle, Market } from '../api/types'
import type { DailyReading } from '../hooks/useDailyBars'
import { csvTable } from './csv'
import { analyzeDaily, dailyBars, dateLabel, priceSignals, type Comparison } from './deskAnalytics'

export const MAX_SCREEN = 12
export type Trend = 'any' | 'above20' | 'below20' | 'both'
export interface FilterInput {
  trend: Trend
  minReturn: string
  maxDrawdown: string
  minVolume: string
}
export const noFilters: FilterInput = { trend: 'any', minReturn: '', maxDrawdown: '', minVolume: '' }

export interface ScreenRow {
  symbol: string
  from: number
  to: number
  provider: string
  at: number
  observations: number
  close: number
  change: number
  drawdown: number
  volatility: number | null
  volume: number | null
  ma20: number | null
  ma60: number | null
  rsi: number | null
  highGap: number | null
  bars: Candle[]
}

export type SortBy = 'symbol' | 'close' | 'change' | 'drawdown' | 'volatility' | 'volume' | 'ma20' | 'ma60' | 'rsi' | 'highGap'
export type SortOrder = 'asc' | 'desc'
type Exclusion = { symbol: string; reason: string }

export function buildScreen(data: DailyReading[], period: number) {
  const excluded: Exclusion[] = []
  const entries = data.flatMap(({ symbol, data: reading, error }) => {
    if (!reading || error) {
      excluded.push({ symbol, reason: '조회 실패' })
      return []
    }
    const bars = dailyBars(reading.candles)
    if (!Number.isInteger(period) || period < 1 || bars.length <= period) {
      excluded.push({ symbol, reason: `일봉 ${bars.length}개 · ${period + 1}개 필요` })
      return []
    }
    return [{ symbol, bars, end: bars[bars.length - 1].time, provider: reading.provider, at: reading.updatedAt,
      dates: bars.slice(-period - 1).map(b => b.time).join(',') }]
  })
  const to = entries.length ? Math.max(...entries.map(r => r.end)) : null
  const sources = new Set(entries.map(r => r.provider))
  const windows = new Map<string, number>()
  for (const row of entries) {
    if (row.end === to) windows.set(row.dates, (windows.get(row.dates) ?? 0) + 1)
  }
  // Rank the largest group on an identical session calendar, breaking ties by selection order.
  const mostCommon = [...windows].sort((a, b) => b[1] - a[1])[0]?.[0]
  const rows: ScreenRow[] = []
  for (const entry of entries) {
    const { symbol, provider, bars, at, end } = entry
    const reason = sources.size > 1 ? '시세 제공처가 서로 다름' :
      end !== to ? `마지막 일봉 ${dateLabel(end)}` : entry.dates !== mostCommon ? '거래일 구성이 다름' : ''
    if (reason) {
      excluded.push({ symbol, reason })
      continue
    }
    const info = priceSignals(bars)
    const result = analyzeDaily([{ symbol, bars }], period)
    const line = result.lines[0]
    rows.push({
      symbol, provider, at, from: result.times[0], to: end, bars, observations: result.samples,
      close: line.prices[period], change: line.returns[period], drawdown: line.mdd, volatility: line.volatility,
      volume: info.relativeVolume, ma20: info.ma20Gap, ma60: info.ma60Gap, rsi: info.rsi, highGap: info.distanceHigh,
    })
  }
  return { rows, excluded, from: rows[0]?.from ?? null, to, provider: rows[0]?.provider }
}

function threshold(value: string, min: number, max = Number.MAX_SAFE_INTEGER) {
  const raw = value.trim()
  if (!raw) return null
  if (!/^[+-]?(?:\d+\.?\d{0,2}|\.\d{1,2})$/.test(raw)) return NaN
  const n = Number(raw)
  return n >= min && n <= max ? n : NaN
}

export function parseFilters(filters: FilterInput) {
  const minReturn = threshold(filters.minReturn, -100)
  const maxDrawdown = threshold(filters.maxDrawdown, 0, 100)
  const minVolume = threshold(filters.minVolume, 0)
  if ([minReturn, maxDrawdown, minVolume].some(n => Number.isNaN(n))) return null
  return { minReturn, maxDrawdown, minVolume, trend: filters.trend }
}

export function filterScreen(rows: ScreenRow[], filters: NonNullable<ReturnType<typeof parseFilters>>) {
  const { minReturn, maxDrawdown, minVolume, trend } = filters
  const round = (n: number) => Number(n.toFixed(2))
  return rows.filter(r => {
    if (minReturn != null && round(r.change) < minReturn) return false
    if (maxDrawdown != null && -round(r.drawdown) > maxDrawdown) return false
    if (minVolume != null && (r.volume == null || round(r.volume) < minVolume)) return false
    if (trend === 'any') return true
    if (r.ma20 == null) return false
    if (trend === 'below20') return r.ma20 < 0
    return r.ma20 >= 0 && (trend !== 'both' || (r.ma60 != null && r.ma60 >= 0))
  })
}

export function sortScreen(rows: ScreenRow[], key: SortBy, direction: SortOrder) {
  const sign = direction === 'asc' ? 1 : -1
  return [...rows].sort((a, b) => {
    const x = a[key]
    const y = b[key]
    if (x == null || y == null) return x == null ? (y == null ? 0 : 1) : -1
    if (typeof x === 'number' && typeof y === 'number') return (x - y) * sign
    return a.symbol.localeCompare(b.symbol, 'en') * sign
  })
}

const pct = (n: number | null) => n == null ? null : Number(n.toFixed(6))
const currency = (market: Market) => market === 'KR' ? 'KRW' : 'USD'

export function screenCsv(market: Market, rows: ScreenRow[], names: ReadonlyMap<string, string>) {
  return csvTable([
    ['시장:종목코드', '종목명', '시작일', '종료일', '기간(거래일)', '통화', '종가', '수익률(%)', '최대 낙폭(%)',
      '연 변동성(%)', '거래량(직전 20일 평균 대비 배수)', '20일선 대비(%)', '60일선 대비(%)', 'RSI(14일)',
      '252일 고점 대비(%)', '제공처', '조회 시각(UTC)'],
    ...rows.map(r => [
      `${market}:${r.symbol}`, names.get(r.symbol), dateLabel(r.from), dateLabel(r.to), r.observations,
      currency(market), r.close, pct(r.change), pct(r.drawdown), pct(r.volatility), pct(r.volume), pct(r.ma20),
      pct(r.ma60), pct(r.rsi), pct(r.highGap), r.provider, new Date(r.at).toISOString(),
    ]),
  ])
}

export function comparisonCsv(market: Market, result: Comparison, provider: string) {
  return csvTable([
    ['거래일', '제공처', ...result.lines.flatMap(line => {
      const code = `${market}:${line.symbol}`
      return [`${code} 종가(${currency(market)})`, `${code} 누적 수익률(%)`, `${code} 낙폭(%)`]
    })],
    ...result.times.map((t, i) => [dateLabel(t), provider,
      ...result.lines.flatMap(line => [line.prices[i], pct(line.returns[i]), pct(line.drawdowns[i])])]),
  ])
}
