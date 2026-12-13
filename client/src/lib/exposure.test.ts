import { describe, expect, it } from 'vitest'
import { accountSummary } from './accountSummary'
import { exposure, reprice } from './exposure'

const rows = [
  { symbol: '005930', name: '삼성전자', currency: 'KRW', quantity: 10, lastPrice: 71000, marketValue: { amount: 700000, amountAfterCost: 698500 } },
  { symbol: '000660', currency: 'KRW', quantity: 2, marketValue: { amount: 300000 } },
  { symbol: 'MSFT', currency: 'USD', quantity: 2.5, lastPrice: 205.51 },
  { symbol: 'NVDA', currency: 'USD', quantity: 3, marketValue: { amount: 400 } },
  { symbol: 'NVDA', currency: 'USD', quantity: 1, marketValue: { amount: 200 } },
]
const inputs = (items: unknown[]) => accountSummary({ holdings: { items } }).holdings.items
const portfolio = exposure(inputs(rows))

describe('보유 종목 비중과 평가액 변화', () => {
  it('두 통화는 더하지 않고 동일 종목을 묶으며 비용 차감 전 평가액을 우선한다', () => {
    expect(portfolio.KRW.total).toBe(1_000_000)
    expect(portfolio.KRW.positions.map(p => p.weight)).toEqual([70, 30])
    expect(portfolio.USD.total).toBeCloseTo(1113.775)
    expect(portfolio.USD.positions[0]).toMatchObject({ symbol: 'NVDA', amount: 600 })
    expect(portfolio.USD.estimated).toBe(1)
    expect(portfolio.omitted).toBe(0)
  })

  it('같은 통화 전체 또는 선택한 한 종목의 가격 변화만 반영한다', () => {
    expect(reprice(portfolio.KRW, null, -10)).toEqual({ after: 900000, change: -100000, percent: -10 })
    expect(reprice(portfolio.KRW, '005930', -10)).toEqual({ after: 930000, change: -70000, percent: -7 })
    expect(reprice(portfolio.KRW, '000660', 20)).toEqual({ after: 1060000, change: 60000, percent: 6 })
    expect(reprice(portfolio.USD, null, -100)?.after).toBe(0)
    expect(reprice(portfolio.USD, 'MSFT', 0)?.change).toBe(0)
  })

  it('잘못된 종목·통화·평가액은 제외 건수를 남기고 빈 통화 계산은 거절한다', () => {
    const result = exposure(inputs([{ ...rows[0], currency: null }, { ...rows[0], lastPrice: null, marketValue: {} },
      { ...rows[0], quantity: -1 }, { ...rows[0], marketValue: { amount: -5 } }, rows[1]]))
    expect(result.omitted).toBe(4)
    expect(result.KRW.total).toBe(300000)
    expect(reprice(result.USD, null, 10)).toBeNull()
    expect(reprice(result.KRW, 'MSFT', -10)).toBeNull()
    expect(reprice(result.KRW, null, -101)).toBeNull()
    expect(reprice(result.KRW, null, Infinity)).toBeNull()
  })

  it('금액이 아주 커지더라도 표시에 무한대가 생기지 않는다', () => {
    const invalid = exposure(inputs([{ ...rows[0], lastPrice: Number.MAX_VALUE, marketValue: {} }]))
    expect(invalid.omitted).toBe(1)
    expect(invalid.KRW.total).toBe(0)
  })
})
