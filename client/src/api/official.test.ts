import { describe, expect, it } from 'vitest'
import { filterFilings, financialMetrics, formatBp, yearChange } from '../lib/official'
import { officialUrl, parseEconomy, parseCurve, parseFilings, parseFinancials, type Annual } from './official'
import type { Market } from './types'

const company: { market: Market; symbol: string } = { market: 'US', symbol: 'AAPL' }
const base = {
  ...company, source: 'sec', status: 'ready', received_at: '2026-12-10T05:10:00Z',
  search_url: 'https://www.sec.gov/edgar/browse/?CIK=AAPL',
}
const filing = {
  filed: '2026-12-10', kind: '연간 보고서', title: '10-K', details: 'Annual report', amended: false,
  url: 'https://www.sec.gov/Archives/edgar/data/123/0000000123-26-000001-index.html',
}
const period: Annual = {
  period_end: '2025-12-31', filed: '2026-04-03', url: null, revenue: 120, operating_income: 18, net_income: -4,
  operating_cash_flow: null, assets: 90, liabilities: 70, equity: 20,
}
const prior: Annual = { ...period, period_end: '2024-12-31', revenue: 100, operating_income: 10, net_income: -5, equity: 0 }

describe('official disclosures and statements', () => {
  it('rejects source, symbol, date and currency mismatches', () => {
    expect(() => parseFilings({ ...base, source: 'dart', data: [] }, company)).toThrow()
    expect(() => parseFilings({ ...base, symbol: 'NVDA', data: [] }, company)).toThrow()
    expect(() => parseFilings({ ...base, data: [{ ...filing, filed: '2026-02-30' }] }, company)).toThrow()
    expect(() => parseFinancials({ ...base, data: { currency: 'KRW', basis: '연결', periods: [period] } }, company)).toThrow()
    expect(() => parseFinancials({ ...base, data: { currency: 'USD', basis: '연결', periods: [{ ...period, equity: '—' }] } }, company)).toThrow()
    expect(() => parseFinancials({ ...base, status: 'mock', data: null }, company)).toThrow()
  })

  it('keeps source errors, stale data and a successful empty feed distinct', () => {
    expect(parseFilings({ ...base, data: [] }, company).data).toEqual([])
    expect(parseFilings({ ...base, data: [filing], status: 'stale' }, company).status).toBe('stale')
    const result = parseFilings({ ...base, data: null, status: 'not_configured', received_at: null }, company)
    expect(result.data).toBeNull()
    expect(result.searchUrl).toBe(base.search_url)
    expect(() => parseFilings({ ...base, status: 'unavailable', received_at: null, data: [filing] }, company)).toThrow()
  })

  it('opens only HTTPS links on the intended official site', () => {
    expect(officialUrl(filing.url, 'US')).toBe(filing.url)
    for (const url of ['https://www.sec.gov.fake.test/page', 'javascript:test', 'https://login@www.sec.gov/page',
      'http://www.sec.gov/', 'https://www.sec.gov:1111/', 'https://dart.fss.or.kr/']) {
      expect(officialUrl(url, 'US')).toBeNull()
    }
    const result = parseFilings({ ...base, data: [{ ...filing, url: 'https://invalid.test' }] }, company)
    expect(result.data?.[0].url).toBeNull()
  })

  it('filters filings by amendments and multiple search terms', () => {
    const amended = { ...filing, title: '10-K/A', amended: true }
    expect(filterFilings([filing, amended], '10-K 2026', true)).toEqual([amended])
    expect(filterFilings([filing, amended], '10-q', false)).toEqual([])
  })

  it('calculates year changes only for comparable annual periods and nonzero bases', () => {
    const data = parseFinancials({ ...base, data: { currency: 'USD', basis: '미국 회계기준', periods: [period, prior] } }, company)
    expect(data.data?.periods).toEqual([period, prior])
    const changes = Object.fromEntries(financialMetrics.map(m => [m.label, yearChange(m, [period, prior])]))
    expect(changes['매출']).toBe('+20.0%')
    expect(changes['영업이익률']).toBe('+5.0%p')
    expect(changes['순이익']).toBe('—')
    expect(changes['부채비율']).toBe('—')
    expect(yearChange(financialMetrics[0], [period, { ...prior, period_end: '2023-12-31' }])).toBe('—')
  })

  it('preserves a negative spread and unavailable yield observations', () => {
    const point = { term: '2년', rate: 4.1, previous: null, comparison: null, change_bp: null }
    const curve = {
      date: '2026-12-10', previous_date: null, comparison_date: null, partial: true,
      spread_10y_2y_bp: -12, spread_10y_3m_bp: null, points: [point, { ...point, term: '10년', rate: 3.98 }],
    }
    const result = parseCurve({ ...base, source: 'treasury', data: curve })
    expect(result.data).toEqual(curve)
    expect(formatBp(curve.spread_10y_2y_bp)).toBe('-12bp')
    expect(formatBp(null)).toBe('—')
    expect(() => parseCurve({ ...base, source: 'treasury', data: { ...curve, points: [] } })).toThrow()
  })
})
describe('미국 물가·고용', () => {
  const months = Array.from({length: 13}, (_, i) => ({
    month: new Date(Date.UTC(2025, 11 + i, 1)).toISOString().slice(0, 7), raw: 154423, value: i === 2 ? null : i * -1000,
    preliminary: i >= 11, noted: false,
  }))
  const read = (series: unknown[]) => parseEconomy({ ...base, source: 'bls', data: { series } })
  it('증감이 음수여도 그대로 표시하고 자료 공백과 잠정치를 보존한다', () => {
    const jobs = { id: 'CES0000000001', months }
    expect(read([jobs]).data?.series[0]).toEqual(jobs)
    expect(read([jobs]).data?.series[0].months[2].value).toBeNull()
    expect(() => read([jobs, jobs])).toThrow()
    expect(() => read([{ ...jobs, id: 'UNKNOWN' }])).toThrow()
  })
  it('중복 월이나 순서가 바뀐 월, 유효하지 않은 날짜와 단위를 거절한다', () => {
    const replace = (change: object) => read([{ id: 'CES0000000001', months: [...months.slice(0, -1), { ...months[12], ...change }] }])
    expect(() => replace({ month: '2026-11' })).toThrow()
    expect(() => replace({ month: '2027-01' })).toThrow()
    expect(() => replace({ month: '2026-13' })).toThrow()
    expect(() => replace({ value: NaN })).toThrow()
    expect(() => replace({ preliminary: 1 })).toThrow()
    expect(() => read([{ id: 'LNS14000000', months }])).toThrow()
  })
})
