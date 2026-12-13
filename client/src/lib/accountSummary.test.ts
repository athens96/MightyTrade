import { describe, it, expect } from 'vitest'
import { accountSummary, canSetOco, orderRows } from './accountSummary'
const row = { symbol: '005930', name: '삼성전자', quantity: 3, lastPrice: 71400, currency: 'KRW',
  profitLoss: { ratePct: 2, amount: 4200 }, marketValue: { amount: 214200 } }
const summary = { broker: 'toss', holdings: { items: [row] }, buying_power: { KRW: 0, USD: 5000.5 } }

describe('계좌 응답의 표시와 주문 가능 여부', () => {
  it('0원과 미제공을 구분하고 누락된 합계나 수수료를 만들지 않는다', () => {
    const s = accountSummary(summary)
    expect(s.buying_power.KRW).toBe(0)
    expect(s.holdings.profitLoss.amount.krw).toBeNull()
    expect(s.holdings.items[0].marketValue.amountAfterCost).toBeNull()
    expect(canSetOco(s, s.holdings.items[0])).toBe(true)
  })
  it('이전 보유 내역 형식도 읽고 확인할 수 없는 통화로 조건 주문을 열지 않는다', () => {
    const s = accountSummary({ broker: 'toss', holdings: { holdings: [
      { symbol: '005930', quantity: 10, name: '삼성전자', ratePct: 5.25, rateAfterCostPct: 5, lastPrice: 71000 },
    ] } })
    expect(s.holdings.items[0].profitLoss.ratePct).toBe(5.25)
    expect(s.holdings.items[0].currency).toBeNull()
    expect(canSetOco(s, s.holdings.items[0])).toBe(false)
    expect(s.buying_power.USD).toBeNull()
  })
  it('키움에서 미제공하는 당일 손익·차감 후 값은 비워 두고 조건주문을 열지 않는다', () => {
    const s = accountSummary({ ...summary, broker: 'kiwoom', holdings: { items: [
      { ...row, dailyProfitLoss: { amount: 0, ratePct: 0 } },
    ], dailyProfitLoss: { amount: { krw: 0 }, ratePct: 0 } } })
    expect(s.holdings.dailyProfitLoss.amount.krw).toBeNull()
    expect(s.holdings.items[0].dailyProfitLoss.ratePct).toBeNull()
    expect(canSetOco(s, s.holdings.items[0])).toBe(false)
  })
  it('누락된 보유·주문 배열이나 이상 수량을 비어 있는 계좌로 바꾸지 않는다', () => {
    expect(() => accountSummary({})).toThrow()
    expect(() => accountSummary({ holdings: { items: [{ ...row, quantity: NaN }] } })).toThrow()
    expect(() => orderRows({})).toThrow()
    expect(() => orderRows({ items: [null] })).toThrow()
    expect(orderRows({ items: [] })).toEqual([])
  })
})
