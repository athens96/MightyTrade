import { describe, expect, it } from 'vitest'
import type { Candle, Quote } from '../api/types'
import { applyCurrentPrice, parseBook, parseSnapshot, parseTick, tradeMillis } from './marketStream'
import { mergeRealtimeTick, seedQuoteFromWatch, superseded } from './marketRefresh'

const seconds = (time: string) => Date.parse(time) / 1000
const candle = (time: string): Candle => ({ time: seconds(time), open: 100, high: 105, low: 95, close: 100, volume: 45 })
const q: Quote = { market: 'US', symbol: 'AAPL', price: 110, currency: 'USD', change: 10, change_pct: 10,
  time: seconds('2026-12-11T15:33:01Z'), receivedAt: Date.parse('2026-12-11T15:33:02Z'), provider: 'toss' }
const event = { price: 104, volume: 30, currency: 'USD', timestamp: '2026-12-11T15:32:00Z' }

describe('호가와 차트의 종목·시점 구분', () => {
  it('관심 목록을 조회하는 도중 더 최근 체결을 받으면 늦은 응답을 무시한다', () => {
    expect(superseded(q, { ...q, price: 101 }, q.time * 1000)).toBe(true)
    expect(superseded(q, { ...q, time: q.time - 1 }, q.time * 1000 + 5000)).toBe(true)
    expect(superseded(q, { ...q, time: q.time + 6 }, q.time * 1000 + 5000)).toBe(false)
    expect(superseded(q, { ...q, provider: 'mock' }, q.time * 1000)).toBe(false)
  })
  it('거래소 시간의 일자와 주차를 지키고 지난 봉은 보존한다', () => {
    const friday = [candle('2026-12-11T00:00:00Z')]
    expect(applyCurrentPrice(friday, { ...q, time: seconds('2026-12-12T00:15:00Z') }, '1d')[0]).toMatchObject({ high: 110, close: 110, volume: 45 })
    expect(applyCurrentPrice(friday, { ...q, market: 'KR', time: seconds('2026-12-11T15:01:00Z') }, '1d')).toBe(friday)
    const monday = [candle('2026-12-07T00:00:00Z')]
    expect(applyCurrentPrice(monday, q, '1w')[0].close).toBe(110)
    expect(applyCurrentPrice(monday, { ...q, time: seconds('2026-12-14T16:30:00Z') }, '1w')).toBe(monday)
    expect(friday[0].close).toBe(100)
  })

  it('분봉 구간이 같고 시세 제공처가 일치할 때만 종가를 갱신한다', () => {
    const bars = [candle('2026-12-11T15:30:00Z')]
    expect(applyCurrentPrice(bars, q, '1m')).toBe(bars)
    expect(applyCurrentPrice(bars, q, '5m')[0].close).toBe(110)
    expect(applyCurrentPrice(bars, q, '5m', 'mock')).toBe(bars)
    expect(applyCurrentPrice(bars, { ...q, time: Number.NaN }, '1d')).toBe(bars)
  })

  it('선택한 종목이나 통화가 다르거나 더 오래된 체결은 버린다', () => {
    expect(seedQuoteFromWatch('US', 'NVDA', q)).toBeNull()
    expect(seedQuoteFromWatch('US', 'AAPL', { ...q, price: 0 })).toBeNull()
    expect(seedQuoteFromWatch('KR', 'AAPL', { ...q, market: 'KR' })).toBeNull()
    expect(seedQuoteFromWatch('US', 'AAPL', q)).toMatchObject({ provider: q.provider, receivedAt: q.receivedAt })
    expect(mergeRealtimeTick(q, event, 'US', 'NVDA')).toBeNull()
    expect(mergeRealtimeTick(q, event)).toBe(q)
    expect(mergeRealtimeTick(q, { ...event, currency: 'KRW', timestamp: '153430' })).toBe(q)
    expect(mergeRealtimeTick(q, { ...event, timestamp: '2026-12-11T15:35:00Z' }, 'US', 'AAPL', q.time * 1000 + 120000)?.time).toBe(seconds('2026-12-11T15:35:00Z'))
  })

  it('원본 시각과 수신 시각을 구분하고 시각이 불완전한 체결에 예전 날짜를 붙이지 않는다', () => {
    const received = Date.parse('2026-12-11T15:35:02Z')
    const seed = seedQuoteFromWatch('US', 'AAPL', { ...q, reported_time: q.time })
    expect(seed?.reported_time).toBe(q.time)
    expect(mergeRealtimeTick(seed, { ...event, timestamp: '153500' }, 'US', 'AAPL', received)?.reported_time).toBeUndefined()
    const trade = mergeRealtimeTick(seed, { ...event, timestamp: '2026-12-11T15:35:00Z' }, 'US', 'AAPL', received)
    expect(trade?.reported_time).toBe(received / 1000 - 2)
    expect(trade?.receivedAt).toBe(received)
  })

  it('조회 결과가 다른 종목이거나 출처가 불분명하면 화면에 쓰지 않는다', () => {
    const result = { provider: 'toss', market: 'US', symbol: 'AAPL', orderbook: { asks: [event], bids: [] },
      trades: [event, { ...event, symbol: 'TSLA' }, { ...event, volume: 0 }] }
    expect(parseSnapshot(result, 'US', 'AAPL')?.ticks).toHaveLength(1)
    expect(parseSnapshot(result, 'US', 'TSLA')).toBeNull()
    expect(parseSnapshot(result, 'KR', 'AAPL')).toBeNull()
    expect(parseSnapshot({ ...result, provider: 'other' }, 'US', 'AAPL')).toBeNull()
    expect(parseSnapshot({ ...result, provider: 'mock' }, 'US', 'AAPL')?.ticks).toEqual([])
    expect(parseSnapshot({ ...result, orderbook: null }, 'US', 'AAPL')).toBeNull()
  })

  it('숫자와 호가를 검사하고 키움의 통화 생략과 시각을 처리한다', () => {
    expect(parseTick({ ...event, currency: 'KRW' }, 'US', 'AAPL')).toBeNull()
    expect(parseTick({ ...event, symbol: 'TSLA' }, 'US', 'AAPL')).toBeNull()
    expect(parseTick({ ...event, volume: -10 }, 'US', 'AAPL')).toBeNull()
    expect(parseTick({ price: 3000, volume: 2, timestamp: '132501' }, 'KR', '005930')?.currency).toBe('KRW')
    expect(tradeMillis('132501')).toBeNull()
    expect(tradeMillis(event.timestamp)).toBe(Date.parse(event.timestamp))
    const book = { asks: [{ price: 105, volume: 10 }, { price: 102, volume: 1 }], bids: [] }
    expect(parseBook(book, 'US', 'AAPL')?.asks[0].price).toBe(102)
    expect(parseBook({ ...book, bids: [{ price: -1, volume: 0 }] }, 'US', 'AAPL')).toBeNull()
    expect(parseBook({ ...book, currency: 'KRW' }, 'US', 'AAPL')).toBeNull()
  })
})
