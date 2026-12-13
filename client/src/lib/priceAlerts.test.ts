import { describe, expect, it } from 'vitest'
import type { WatchItem } from '../api/types'
import {
  alertAccountKey, alertSource, changeAlerts, decodeAlerts, detectCrossings, readTarget,
  type AlertFeed, type PriceAlert, type Observations,
} from './priceAlerts'

const start = Date.parse('2026-12-11T15:00:00Z')
const stock: WatchItem = { market: 'US', symbol: 'AAPL', name: '애플' }
const alert: PriceAlert = { id: 'abcdef7890123456', market: 'US', symbol: 'AAPL', target: 100, source: 'toss',
  direction: 'up', createdAt: start, hit: null }
const feed = (price: number, t = start, provider = 'toss'): AlertFeed => ({
  watchlist: [stock], watchlistReady: true, refreshMs: 20000,
  quotesErrorByMarket: { KR: '', US: '' },
  quotesByMarket: { KR: {}, US: { AAPL: { ...stock, provider, price, receivedAt: t, time: t / 1000, currency: 'USD' } } },
})

function prices(series: number[], rule = alert) {
  let prev: Observations = new Map()
  let rows = [rule]
  const hits: number[] = []
  series.forEach((p, i) => {
    const t = start + i * 1000
    const next = detectCrossings(rows, prev, feed(p, t), t)
    const applied = changeAlerts(rows, { kind: 'hit', matches: next.matches })
    hits.push(...applied.fired.map(r => r.hit!.price))
    rows = applied.items
    prev = next.observations
  })
  return hits
}

describe('관심 가격 알림', () => {
  it('등록 시 이미 기준을 넘었어도 반대편에서 다시 도달한 첫 시점에만 울린다', () => {
    expect(prices([101, 102, 100, 99, 100, 101, 99, 105])).toEqual([100])
    expect(prices([99, 105])).toEqual([105])
    expect(prices([100, 101, 102])).toEqual([])
    expect(prices([99, 100, 101, 100, 98], { ...alert, direction: 'down' })).toEqual([100])
    expect(prices([110, 105, 94], { ...alert, direction: 'down' })).toEqual([94])
  })

  it('재접속·수신 중단·오류·마켓 전환·중복 표본은 소급 알림을 만들지 않는다', () => {
    const first = detectCrossings([alert], new Map(), feed(90), start).observations
    const later = start + 1000
    const reading = feed(110, later)
    expect(detectCrossings([alert], new Map(), reading, later).matches).toEqual([])
    expect(detectCrossings([alert], first, feed(110), later).matches).toEqual([])
    expect(detectCrossings([alert], first, feed(110, start - 5000), later).matches).toEqual([])
    for (const invalid of [feed(110, later, 'mock'), feed(110, later, 'kiwoom'),
      { ...reading, watchlist: [] }, { ...reading, refreshMs: 0 }, { ...reading, watchlistReady: false },
      { ...reading, quotesErrorByMarket: { US: 'timeout', KR: '' } }]) {
      const skipped = detectCrossings([alert], first, invalid, later)
      expect(skipped.matches).toEqual([])
      expect(skipped.observations.size).toBe(0)
    }
    const gap = start + 301000
    expect(detectCrossings([alert], first, feed(110, gap), gap).matches).toEqual([])
    expect(detectCrossings([alert], first, reading, later, later + 1).observations.size).toBe(0)
  })

  it('오래된 시세·통화가 다른 응답·자동 갱신 범위 밖의 종목을 거절한다', () => {
    const reading = feed(95)
    expect(alertSource(stock, reading, start + 400000).sample).toBeNull()
    reading.quotesByMarket.US.AAPL.time = start / 1000 - 600
    expect(alertSource(stock, reading, start).sample).toBeNull()
    reading.quotesByMarket.US.AAPL.currency = 'KRW'
    expect(alertSource(stock, reading, start).source).toBeNull()
    expect(alertSource(stock, feed(10, start, 'other'), start).source).toBeNull()
    expect(alertSource(stock, { ...feed(100), watchlist: [...Array.from({ length: 40 }, (_, n) => ({ ...stock, symbol: 'B' + n })), stock] }, start).sample).toBeNull()
  })

  it('계정 키를 분리하고 저장된 다른 사용자나 손상된 값을 거절한다', () => {
    const owner = alertAccountKey('user-1')
    expect(owner).not.toEqual(alertAccountKey('user-2'))
    expect(() => alertAccountKey('')).toThrow()
    expect(decodeAlerts(owner, { owner, items: [alert] })).toEqual([alert])
    expect(() => decodeAlerts(owner, { owner: alertAccountKey('user-2'), items: [alert] })).toThrow()
    expect(() => decodeAlerts(owner, { owner, items: [{ ...alert, target: NaN }] })).toThrow()
    expect(() => decodeAlerts(owner, { owner, items: [{ ...alert, source: 'unknown' }] })).toThrow()
    expect(() => decodeAlerts(owner, { owner, items: [{ ...alert, hit: { price: -1, at: start } }] })).toThrow()
  })

  it('같은 알림의 재등록이나 두 탭이 동시에 기록해도 한 번만 발행한다', () => {
    expect(changeAlerts([alert], { kind: 'add', rule: { ...alert, id: '06784321234abcde' } }).error).toBeTruthy()
    const matches = [{ id: alert.id, price: 101, at: start + 5000 }]
    const result = changeAlerts([alert], { kind: 'hit', matches })
    expect(result.fired).toHaveLength(1)
    expect(changeAlerts(result.items, { kind: 'hit', matches }).fired).toHaveLength(0)
    expect(changeAlerts([], { kind: 'hit', matches }).items).toEqual([])
    expect(changeAlerts(result.items, { kind: 'remove', id: alert.id }).items).toEqual([])
    expect(changeAlerts(result.items, { kind: 'add', rule: { ...alert, id: '06784321234abcde' } }).items).toHaveLength(2)
  })

  it('원화·달러 가격 입력에 허용할 자릿수를 제한한다', () => {
    expect(readTarget('KR', '75,000')).toBe(75000)
    expect(readTarget('KR', '1.5')).toBeNull()
    expect(readTarget('US', '0.1234')).toBe(0.1234)
    for (const s of ['0','-1','0.12345','1e2','9'.repeat(18)]) expect(readTarget('US', s)).toBeNull()
  })

  it('최근 60건만 보관하고 알림 40개 한도를 넘기지 않는다', () => {
    let items: PriceAlert[] = []
    for (let n = 0; n < 120; n++) {
      const id = String(n).padStart(16, '0')
      items = changeAlerts(items, { kind: 'add', rule: { ...alert, id, target: 100 + n } }).items
      if (n < 80) items = changeAlerts(items, { kind: 'hit', matches: [{ id, price: 100 + n, at: start + n + 1 }] }).items
    }
    expect(items).toHaveLength(100)
    expect(items.filter(r => r.hit).map(r => r.hit?.price).at(-1)).toBe(120)
    expect(changeAlerts(items, { kind: 'add', rule: alert }).error).toContain('40')
  })
})
