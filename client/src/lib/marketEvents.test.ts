import { describe, expect, it } from 'vitest'
import type { Filing } from '../api/official'
import type { Candle, WatchItem } from '../api/types'
import { eventPrices, filingDigest, findDisclosures, newsDay, newsDates, newsMarkers, sameEnvironment } from './marketEvents'

const apple: WatchItem = { market: 'US', name: '애플', symbol: 'AAPL' }
const nvda: WatchItem = { market: 'US', name: '엔비디아', symbol: 'NVDA' }
const filing: Filing = { filed: '2026-11-10', kind: '10-Q', title: '분기 보고서', details: '', amended: false, url: null }
const record = { source: 'sec', status: 'ready', received_at: '2026-12-11T10:12:30Z', data: [filing] } as const
const bar = (day: string, close: number): Candle => ({ time: Date.parse(day) / 1000, open: close, high: close + 5, low: close - 4, close, volume: 200 })
const bars = [bar('2026-11-06', 100), bar('2026-11-09', 110), bar('2026-11-10', 90), bar('2026-11-11', 111)]

describe('관심종목 공시와 기사 날짜 전후', () => {
  it('다른 회사의 같은 무제목 링크를 유지하고 실제 중복만 합치며 정정·이전 자료를 표시한다', () => {
    const amended = { ...filing, filed: '2026-11-12', amended: true }
    const d = filingDigest([
      { stock: apple, feed: { ...record, data: [filing, filing, amended] } },
      { stock: nvda, feed: { ...record, data: [filing], status: 'stale' } },
      { stock: { ...apple, symbol: 'ABC' }, feed: null },
      { stock: { ...apple, symbol: 'DEF' }, feed: { source: 'sec', status: 'not_found', received_at: null, data: null } },
    ])
    expect(d.items.map(i => i.filing.filed)).toEqual(['2026-11-12', '2026-11-10', '2026-11-10'])
    expect(d.items.find(i => i.stock.symbol === 'NVDA')?.stale).toBe(true)
    expect(d.missing.map(r => r.stock.symbol)).toEqual(['ABC', 'DEF'])
    expect(findDisclosures(d.items, '애플 10-q', true)).toHaveLength(1)
    expect(findDisclosures(d.items, 'nvda 분기', false)).toHaveLength(1)
  })

  it('기사의 절대 시각을 거래소 현지 날짜로 바꾸고 시각이 불완전하면 추정하지 않는다', () => {
    expect(newsDay('US', '2026-07-04T02:30:00Z')).toBe('2026-07-03')
    expect(newsDay('US', '2026-01-03T04:30:00Z')).toBe('2026-01-02')
    expect(newsDay('KR', '2026-07-04T16:30:00Z')).toBe('2026-07-05')
    expect(newsDay('US', '2026-07-04T16:30')).toBeNull()
    expect(newsDay('US', null)).toBeNull()
    expect(sameEnvironment('mock', 'toss')).toBe(false)
    expect(sameEnvironment('sec', 'mock')).toBe(false)
    expect(sameEnvironment('naver', 'kiwoom')).toBe(true)
    for (const provider of ['google_news', 'yahoo_rss']) {
      expect(sameEnvironment(provider, 'toss')).toBe(true)
      expect(sameEnvironment(provider, 'mock')).toBe(false)
    }
    expect(sameEnvironment('unavailable', 'toss')).toBe(false)
  })

  it('기사의 현지 발행일을 묶고 같은 일봉에 겹치는 주말과 월요일을 한 점으로 표시한다', () => {
    const days = newsDates('US', [
      '2026-11-07T04:00:00Z', '2026-11-06T22:45:00Z', '2026-11-07T16:00:00Z',
      '2026-11-09T10:00:00Z', '2026-11-12T10:00:00Z', '2026-11-01T12:00:00Z', null, 'bad',
    ].map(published_at => ({ published_at })))
    expect(days.map(d => [d.day, d.count])).toEqual([
      ['2026-11-12', 1], ['2026-11-09', 1], ['2026-11-07', 1], ['2026-11-06', 2], ['2026-11-01', 1],
    ])
    const times = bars.map(b => b.time)
    const news = { days, source: 'yahoo', selected: '2026-11-07' }
    const result = newsMarkers(times, 'kiwoom', news)
    expect(result?.indices).toEqual([0, 1])
    expect(result?.marker).toBe(1)
    expect(result?.nextDay(0)).toBe('2026-11-06')
    expect(result?.nextDay(1)).toBeNull()
    expect(newsMarkers(times, 'kiwoom', { ...news, selected: null })?.nextDay(1)).toBe('2026-11-09')
    expect(newsMarkers(times, 'kiwoom', { ...news, selected: '2026-11-09' })?.nextDay(1)).toBe('2026-11-07')
    expect(newsMarkers(times, 'mock', news)).toBeNull()
    expect(newsMarkers([], 'kiwoom', news)).toBeNull()
    for (const selected of ['2026-11-12', '2026-11-01', '2026-11-10', null]) {
      expect(newsMarkers(times, 'toss', { ...news, selected })?.marker).toBeUndefined()
    }
  })

  it('주말에는 접수일 뒤 첫 일봉을 표시하고 직전 종가와 비교한다', () => {
    const view = eventPrices('AAPL', bars, '2026-11-07')
    expect(view?.day).toBe('2026-11-09')
    expect(view?.points[0].price).toBe(100)
    expect(view?.points[1].change).toBeCloseTo(10)
    expect(view?.points[2].change).toBeCloseTo(-10)
    expect(view?.points[3].price).toBeNull()
    expect(view?.result.times[view.index]).toBe(bars[1].time)
  })

  it('비교할 두 종가가 없거나 비정상 날짜이면 수익률을 만들지 않는다', () => {
    for (const date of ['2026-11-05', '2026-11-06', '2026-11-12', '2026-11-31', '2026-1-1', '']) {
      expect(eventPrices('AAPL', bars, date)).toBeNull()
    }
    const view = eventPrices('AAPL', bars, '2026-11-11')
    expect(view?.points[1].change).toBeCloseTo(23.33333)
    expect(view?.points[2].price).toBeNull()
    expect(view?.result.lines[0].returns.at(-2)).toBe(0)
  })
})
