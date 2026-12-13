import type { Candle } from '../api/types'
import { atr, rsi } from '../indicators/calc'
import { sma } from '../indicators/math'

export const periods = [5, 21, 63, 126, 252] as const
export const MIN_DAILY_SAMPLES = 20
const DAY = 86_400

export function dailyBars(input: Candle[], now = Date.now() / 1000): Candle[] {
  const unique = new Map<number, Candle>()
  for (const row of input) {
    if (!Number.isFinite(row.time) || row.time <= 0 || row.time > now || !Number.isFinite(row.close) || row.close <= 0) continue
    // Daily bar timestamps carry the provider's session date as a UTC date.
    const date = Math.floor(row.time / DAY) * DAY
    unique.set(date, { ...row, time: date })
  }
  return [...unique.values()].sort((a, b) => a.time - b.time)
}

export function dateLabel(time: number) {
  return new Date(time * 1000).toISOString().slice(0, 10)
}

function mean(values: number[]) {
  return values.reduce((sum, v) => sum + v, 0) / values.length
}

function covariance(a: number[], b: number[]) {
  const ma = mean(a)
  const mb = mean(b)
  return a.reduce((sum, x, i) => sum + (x - ma) * (b[i] - mb), 0) / (a.length - 1)
}

function correlation(a: number[], b: number[], varA: number, varB: number) {
  if (a.length < MIN_DAILY_SAMPLES || varA < 1e-18 || varB < 1e-18) return null
  return Math.max(-1, Math.min(1, covariance(a, b) / Math.sqrt(varA * varB)))
}

export interface PriceLine {
  symbol: string
  prices: number[]
  returns: number[]
  drawdowns: number[]
  mdd: number
  volatility: number | null
  correlation: number | null
  beta: number | null
}

export interface Comparison {
  times: number[]
  lines: PriceLine[]
  samples: number
  skipped: number
  correlations: (number | null)[][]
}

export function analyzeDaily(series: { symbol: string; bars: Candle[] }[], period: number): Comparison {
  const empty: Comparison = { times: [], lines: [], samples: 0, skipped: 0, correlations: [] }
  if (series.length === 0 || !Number.isInteger(period) || period < 1) return empty
  const histories = series.map(s => new Map(dailyBars(s.bars).map(bar => [bar.time, bar.close])))
  const union = [...new Set(histories.flatMap(m => [...m.keys()]))].sort((a, b) => a - b)
  const times = union.filter(t => histories.every(m => m.has(t))).slice(-period - 1)
  if (times.length < 2) return empty
  const indices = new Map(union.map((t, i) => [t, i]))
  const consecutive = times.map((t, i) => i > 0 && indices.get(t) === indices.get(times[i - 1])! + 1)
  const samples = consecutive.filter(Boolean).length
  const skipped = indices.get(times.at(-1)!)! - indices.get(times[0])! + 1 - times.length
  const prices = histories.map(h => times.map(t => h.get(t)!))
  const daily = prices.map(p => p.flatMap((v, i) => consecutive[i] ? [v / p[i - 1] - 1] : []))
  const enough = samples >= MIN_DAILY_SAMPLES
  const variances = daily.map(r => enough ? covariance(r, r) : 0)
  const correlations = daily.map((r, i) => daily.map((s, j) => correlation(r, s, variances[i], variances[j])))
  const lines = series.map(({ symbol }, i) => {
    const p = prices[i]
    let peak = p[0]
    const drawdowns = p.map(v => {
      peak = Math.max(peak, v)
      return (v / peak - 1) * 100
    })
    return {
      symbol, prices: p, returns: p.map(v => (v / p[0] - 1) * 100), drawdowns,
      mdd: Math.min(...drawdowns),
      volatility: enough ? Math.sqrt(variances[i] * 252) * 100 : null,
      correlation: correlations[i][0],
      beta: enough && variances[0] >= 1e-18 ? covariance(daily[i], daily[0]) / variances[0] : null,
    }
  })
  return { times, lines, samples, skipped, correlations }
}

function finite(v: number | null | undefined) {
  return v != null && Number.isFinite(v) ? v : null
}

export function priceSignals(input: Candle[]) {
  const bars = dailyBars(input)
  const close = bars.map(b => b.close)
  const last = close.at(-1)
  const avg20 = sma(close, 20).at(-1)
  const avg60 = sma(close, 60).at(-1)
  const high = bars.map(b => b.high)
  const validRange = (b: Candle) => Number.isFinite(b.high) && b.high >= b.close
    && Number.isFinite(b.low) && b.low > 0 && b.low <= b.close
  const peak = high.length >= 252 && bars.slice(-252).every(validRange) ? Math.max(...high.slice(-252)) : null
  const volume = bars.map(b => b.volume)
  const baseline = volume.length >= 21 && volume.slice(-21).every(v => Number.isFinite(v) && v >= 0)
    ? mean(volume.slice(-21, -1)) : null
  const range = bars.length >= 14 && bars.every(validRange) ? finite(atr({
    time: bars.map(b => b.time), open: bars.map(b => b.open), close, high,
    low: bars.map(b => b.low), volume,
  }, 14).at(-1)) : null
  const gap = (n?: number | null) => n && last ? finite((last / n - 1) * 100) : null
  return {
    rsi: finite(rsi(close, 14).at(-1)), atr: range,
    relativeVolume: baseline ? finite(volume.at(-1)! / baseline) : null,
    ma20Gap: gap(avg20), ma60Gap: gap(avg60), distanceHigh: gap(peak),
  }
}
