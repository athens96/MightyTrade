import { describe, expect, it } from 'vitest'
import type { Candle } from '../api/types'
import { analyzeDaily, dailyBars, priceSignals } from './deskAnalytics'

const day = 86_400
const d0 = Date.UTC(2024, 0, 2) / 1000
function bar(close: number, i: number): Candle {
  return { time: d0 + i * day, open: close, high: close + 1, low: close - 1, close, volume: 10 }
}
const series = (symbol: string, prices: number[]) => ({ symbol, bars: prices.map(bar) })

describe('공통 날짜의 종가 비교', () => {
  it('잘못된 가격과 미래 날짜를 거르고 날짜 순으로 마지막 값 하나씩 남긴다', () => {
    const input = [bar(99, 1), bar(101, 0), bar(102, 1), bar(0, 2), bar(NaN, 3), bar(4, 999)]
    expect(dailyBars(input, d0 + 10 * day)).toEqual([bar(101, 0), bar(102, 1)])
  })
  it('종목별 시작·종료와 누락이 달라도 동일한 기간으로 비교하고 빠진 날을 하루 수익에 합치지 않는다', () => {
    const a = series('A', [10, 20, 25, 14, 15, 18])
    const b = { symbol: 'B', bars: [bar(20, 1), bar(40, 3), bar(45, 4), bar(47, 7)] }
    const res = analyzeDaily([a, b], 21)
    expect(res.times).toEqual([d0 + day, d0 + 3 * day, d0 + 4 * day])
    expect(res.skipped).toBe(1)
    expect(res.samples).toBe(1)
    expect(res.lines[0].returns.at(-1)).toBeCloseTo(-25)
    expect(res.lines[0].drawdowns.at(-1)).toBeCloseTo(-25)
    expect(res.lines[0].mdd).toBeCloseTo(-30)
    expect(res.lines[1].returns.at(-1)).toBeCloseTo(125)
    expect(res.lines[1].mdd).toBe(0)
    expect(res.lines[1].volatility).toBeNull()
    expect(res.lines[1].correlation).toBeNull()
  })
  it('거래일 수에 맞춰 하루 전 기준점을 한 개 더 포함하고 고점을 새로 잡는다', () => {
    const res = analyzeDaily([series('A', [400, 100, 125, 90])], 2)
    expect(res.lines[0].prices).toEqual([100, 125, 90])
    expect(res.lines[0].returns[0]).toBe(0)
    expect(res.lines[0].mdd).toBeCloseTo(-28)
  })
  it('표본 표준편차와 기준 종목 대비 민감도·상관을 일간 수익으로 구한다', () => {
    function prices(scale: number) {
      const values = [100]
      for (let i = 0; i < 20; i++) values.push(values[i] * (1 + (i % 2 ? -1 : 1) * scale))
      return values
    }
    const res = analyzeDaily([series('A', prices(0.01)), series('B', prices(-0.02)), series('C', prices(0))], 20)
    expect(res.samples).toBe(20)
    expect(res.lines[0].volatility).toBeCloseTo(Math.sqrt(252 * 20 / 19))
    expect(res.lines[1].beta).toBeCloseTo(-2)
    expect(res.lines[1].correlation).toBeCloseTo(-1)
    expect(res.lines[2].correlation).toBeNull()
    expect(res.lines[2].beta).toBeCloseTo(0)
    expect(res.lines[2].volatility).toBe(0)
    expect(res.correlations[1][0]).toBeCloseTo(-1)
    expect(res.correlations[0][2]).toBeNull()
  })
  it('정보가 부족한 경우 선택한 기간의 수익이나 통계를 만들지 않는다', () => {
    expect(analyzeDaily([], 5).lines).toEqual([])
    expect(analyzeDaily([series('A', [10]), series('B', [19, 20])], 5).lines).toEqual([])
    const result = analyzeDaily([series('A', Array(21).fill(12)), series('B', Array(21).fill(10))], 20)
    expect(result.lines[1].beta).toBeNull()
  })
})

describe('가격·거래량 신호', () => {
  it('거래량은 직전 20봉과 비교하고, 최근 252봉의 최고가를 계산한다', () => {
    const candles = Array.from({ length: 253 }, (_, i) => bar(i === 0 ? 500 : 100, i))
    candles[252].volume = 25
    const values = priceSignals(candles)
    expect(values.relativeVolume).toBe(2.5)
    expect(values.distanceHigh).toBeCloseTo((100 / 101 - 1) * 100)
    expect(values.ma20Gap).toBe(0)
    expect(values.atr).toBeCloseTo(2)
  })
  it('자료가 없거나 거래가 없을 때 배수를 지어내지 않는다', () => {
    expect(priceSignals([]).rsi).toBeNull()
    expect(priceSignals([bar(100, 0)]).distanceHigh).toBeNull()
    const candles = Array.from({ length: 22 }, (_, i) => ({ ...bar(42, i), volume: 0 }))
    expect(priceSignals(candles).relativeVolume).toBeNull()
  })
})
