import { describe, expect, it } from 'vitest'
import type { DailyReading } from '../hooks/useDailyBars'
import { analyzeDaily } from './deskAnalytics'
import { csvCell } from './csv'
import { buildScreen, comparisonCsv, filterScreen, parseFilters, screenCsv, sortScreen } from './stockScreen'

const DAY = 86400
const start = Date.UTC(2026, 2, 1) / 1000
const now = (start + 30 * DAY) * 1000
function reading(symbol: string, last = 110, provider = 'toss'): DailyReading {
  const closes = [...Array(20).fill(100), 120, 96, 99, 101, last]
  const candles = closes.map((c, i) => ({ time: start + i * DAY, open: c, high: c + 1, low: c - 1,
    close: c, volume: i === closes.length - 1 ? 250 : 100 }))
  return { symbol, data: { candles, provider, updatedAt: now } }
}
const abc = reading('ABC')
const xyz = reading('XYZ', 90)
const base = { trend: 'any', minReturn: '', maxDrawdown: '', minVolume: '' } as const

describe('관심종목 조건 검색', () => {
  it('수익률은 직전 종가부터, 최대 낙폭은 기간 중 종가 고점부터 계산한다', () => {
    const { rows, from, to } = buildScreen([abc], 5)
    expect(from).toBe(start + 19 * DAY)
    expect(to).toBe(start + 24 * DAY)
    expect(rows[0].change).toBeCloseTo(10)
    expect(rows[0].drawdown).toBeCloseTo(-20)
    expect(rows[0]).toMatchObject({ volume: 2.5, close: 110, volatility: null, ma60: null, symbol: 'ABC' })
  })

  it('오류가 발생한 저장값과 오래되거나 부족한 종목, 날짜가 다른 종목은 따로 표시한다', () => {
    const short = reading('SHORT')
    const gap = reading('GAP')
    const old = reading('OLD')
    short.data!.candles = short.data!.candles.slice(-3)
    gap.data!.candles.splice(-2, 1)
    old.data!.candles.pop()
    const result = buildScreen([gap, abc, old, { ...reading('ERR'), error: 'failed' }, xyz, short], 5)
    expect(result.rows.map(r => r.symbol)).toEqual(['ABC', 'XYZ'])
    expect(result.excluded.map(e => e.symbol).sort()).toEqual(['ERR', 'GAP', 'OLD', 'SHORT'])
    expect(buildScreen([abc, reading('TEST', 111, 'mock')], 5).rows).toHaveLength(0)
    expect(buildScreen([], 5).rows).toHaveLength(0)
  })

  it('등락·거래량·낙폭·추세를 함께 검사하고 반올림 오차와 누락값을 구분한다', () => {
    const result = buildScreen([abc, xyz], 5)
    const filters = parseFilters({ minReturn: '-3', maxDrawdown: '20', minVolume: '2.5', trend: 'above20' })
    expect(filterScreen(result.rows, filters!).map(r => r.symbol)).toEqual(['ABC'])
    expect(filterScreen(result.rows, parseFilters({ ...base, trend: 'both' })!)).toEqual([])
    expect(filterScreen(result.rows, parseFilters({ ...base, maxDrawdown: '19.99' })!)).toEqual([])
    expect(filterScreen(result.rows, parseFilters(base)!)).toHaveLength(2)
    expect(parseFilters({ ...base, maxDrawdown: '100.01' })).toBeNull()
    expect(parseFilters({ ...base, minReturn: '1e4' })).toBeNull()
    expect(parseFilters({ ...base, minVolume: '-1' })).toBeNull()
  })

  it('정렬 방향과 무관하게 없는 값은 마지막이고 원래 표는 보존한다', () => {
    const { rows } = buildScreen([abc, xyz], 5)
    expect(sortScreen(rows, 'change', 'asc')[0].symbol).toBe('XYZ')
    expect(sortScreen(rows, 'change', 'desc')[0].symbol).toBe('ABC')
    const partial = [{ ...rows[0], volume: null }, rows[1]]
    for (const d of ['asc', 'desc'] as const) expect(sortScreen(partial, 'volume', d)[0].symbol).toBe('XYZ')
    expect(partial[0].volume).toBeNull()
  })
})

describe('내가 본 결과만 표로 저장', () => {
  it('수식처럼 보이는 일반 문자는 보호하고 숫자·쉼표·따옴표는 보존한다', () => {
    for (const input of ['=1+1', '   @test', '+ABC', '-ABC', '\t=SUM(1)', '＝1', ' \n＠test']) {
      expect(csvCell(input).startsWith("'")).toBe(true)
    }
    expect(csvCell('A,"B"')).toBe('"A,""B"""')
    expect(csvCell(-12.5)).toBe('-12.5')
    expect(csvCell(Number.NaN)).toBe('')
    expect(csvCell(null)).toBe('')
  })

  it('표시한 순서와 출처·시장·날짜·단위를 담고 계산 불가 값은 빈 칸으로 둔다', () => {
    const result = buildScreen([abc, xyz], 5)
    const csv = screenCsv('US', result.rows.slice(1), new Map([['XYZ', '=test']]))
    expect(csv.startsWith('\uFEFF')).toBe(true)
    expect(csv.split('\r\n')).toHaveLength(2)
    expect(csv).toContain("US:XYZ,'=test")
    expect(csv).toContain('USD')
    expect(csv).toContain('toss')
    expect(csv).toContain('2026-03-25')
    expect(csv).not.toContain('ABC')
    expect(csv).not.toContain('null')
    const trend = analyzeDaily([{ symbol: '005930', bars: abc.data!.candles }], 5)
    const lines = comparisonCsv('KR', trend, 'mock').split('\r\n')
    expect(lines).toHaveLength(7)
    expect(lines[0]).toContain('KR:005930')
    expect(lines[0]).toContain('KRW')
    expect(lines[1]).toContain('100,0,0')
    expect(lines.at(-1)).toContain('110,10,')
    expect(lines[1]).toContain('mock')
  })
})
