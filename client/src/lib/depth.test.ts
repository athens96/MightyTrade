import { describe, expect, it } from 'vitest'
import type { OrderBook } from '../api/market'
import { bookDelay, simulateFill, summarizeBook } from './depth'

const book: OrderBook = {
  currency: 'KRW',
  asks: [{ price: 10_200, volume: 3 }, { price: 10_000, volume: 0 }, { price: 10_100, volume: 2 }],
  bids: [{ price: 9_900, volume: 1 }, { price: 10_000, volume: 5 }],
}

describe('표시 호가의 가격 차이와 수량별 체결 추정', () => {
  it('수량이 있는 최우선 호가와 표시한 단계만 집계한다', () => {
    const depth = summarizeBook(book)
    expect(depth).toMatchObject({ askSize: 5, bidSize: 6, spread: 100, spreadPct: 1, crossed: false })
    expect(depth?.bidPct).toBeCloseTo(600 / 11)
    expect(summarizeBook(book, 1)).toMatchObject({ askSize: 2, bidSize: 5 })
    expect(book.asks[0].price).toBe(10_200)
  })

  it('매수는 낮은 매도 호가부터, 매도는 높은 매수 호가부터 계산한다', () => {
    const depth = summarizeBook(book)!
    expect(simulateFill(depth, 'BUY', 3)).toMatchObject({ filled: 3, unfilled: 0, worst: 10200, amount: 30400, cost: 100 })
    expect(simulateFill(depth, 'BUY', 3)?.average).toBeCloseTo(10133.3333)
    expect(simulateFill(depth, 'SELL', 8)).toMatchObject({ filled: 6, unfilled: 2, worst: 9900, amount: 59900, cost: 100 })
    expect(simulateFill(depth, 'SELL', 5)).toMatchObject({ filled: 5, unfilled: 0, cost: 0 })
  })

  it('같은 가격대를 합치고 소수점 넷째 자리까지 달러 비용을 보존한다', () => {
    const depth = summarizeBook({ currency: 'USD', bids: [{ price: .9996, volume: 20 }],
      asks: [{ price: .9997, volume: 2 }, { price: .9997, volume: 1 }, { price: .9998, volume: 2 }] })!
    expect(depth.asks).toHaveLength(2)
    expect(depth.spread).toBe(.0001)
    expect(simulateFill(depth, 'BUY', 5)).toMatchObject({ amount: 4.9987, cost: .0002, average: .99974 })
  })

  it('반대편 잔량이 없으면 추정하지 않고, 엇갈린 호가는 양쪽 모두 중단한다', () => {
    const oneSide = summarizeBook({ ...book, asks: [] })!
    expect(oneSide.spreadPct).toBeNull()
    expect(simulateFill(oneSide, 'BUY', 100)).toBeNull()
    expect(simulateFill(oneSide, 'SELL', 10)?.filled).toBe(6)
    const crossed = summarizeBook({ ...book, asks: [{ price: 9999, volume: 4 }] })!
    expect(crossed.crossed).toBe(true)
    expect(crossed.spread).toBeNull()
    expect(simulateFill(crossed, 'SELL', 1)).toBeNull()
    expect(summarizeBook({ ...book, bids: [], asks: [] })).toBeNull()
  })

  it('일부 비정상 가격, 잘못된 수량, 정확히 합산할 수 없는 금액을 차단한다', () => {
    for (const qty of [0, -1, .2, Infinity, NaN, 2 ** 54]) {
      expect(simulateFill(summarizeBook(book)!, 'BUY', qty)).toBeNull()
    }
    for (const price of [-1, 0, NaN, Infinity, 1.001]) {
      expect(summarizeBook({ ...book, bids: [{ price, volume: 10 }] })).toBeNull()
    }
    const large = summarizeBook({ ...book, asks: [{ price: 1_000_000, volume: 10 ** 12 }] })!
    expect(simulateFill(large, 'BUY', 10 ** 12)).toBeNull()
  })

  it('응답이 방금 와도 오래된 원본 시각과 미래 시각을 구분한다', () => {
    const now = Date.parse('2026-12-11T15:32:00Z')
    expect(bookDelay(now, now, '2026-12-11T15:31:00Z')).toBe(true)
    expect(bookDelay(now, now, '2026-12-11T15:35:00Z')).toBe(true)
    expect(bookDelay(now, now - 31_000, null)).toBe(true)
    expect(bookDelay(now, now - 10_000, '153159')).toBe(false)
    expect(bookDelay(now, null, null)).toBe(true)
  })
})
