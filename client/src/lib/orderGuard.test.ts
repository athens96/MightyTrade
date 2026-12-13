import { describe, expect, it } from 'vitest'
import type { Order, OrderPreview, OrderRequest, TradingStatus } from '../api/trading'
import { accountDestination, checkPreview, destinationLabel, isUnlocked, orderBudget, orderRequestKey, previewAlive, remainingShares, requestedOrder, validateTicket } from './orderGuard'

const request: OrderRequest = { market: 'KR', symbol: '005930', price: 70040, order_type: 'LIMIT', quantity: 2, side: 'BUY' }
const now = Date.UTC(2026, 0, 1)
const preview: OrderPreview = {
  dry_run: true, market: 'KR', destination: 'toss_live', preview_token: 'test-bound', preview_expires_at: now / 1000 + 120,
  payload: { clientOrderId: 'a'.repeat(32), symbol: '005930', side: 'BUY', orderType: 'LIMIT', quantity: '2', price: '70000', timeInForce: 'DAY' },
  checks: { current_price: 70200, price: 70000, estimated_value: 140000, currency: 'KRW', session: null },
  warnings: [],
}
const status: TradingStatus = { unlocked: true, unlocked_until: new Date(now + 30000).toISOString(), today_orders: 2,
  limits: { max_orders_per_day: 3, max_order_krw: 1_000_000, max_order_usd: 5000, unlock_minutes: 3 } }

describe('주문 확인에서 전송까지', () => {
  it('증권사의 모의·실전 구분이 없으면 실전으로 추정하지 않는다', () => {
    expect(accountDestination({ broker: 'kiwoom' })).toBeNull()
    expect(accountDestination({ broker: 'kiwoom', kiwoom_mock: true })).toBe('kiwoom_mock')
    expect(accountDestination({ broker: 'kiwoom', kiwoom_mock: false })).toBe('kiwoom_live')
    expect(accountDestination({ broker: 'toss' })).toBe('toss_live')
    expect(destinationLabel('kiwoom_mock')).toBe('키움 모의투자')
    expect(destinationLabel('kiwoom_live')).toBe('키움 실거래')
    expect(destinationLabel('sandbox')).toBeNull()
    expect(checkPreview(request, { ...preview, destination: undefined }, now)).toBe(false)
  })
  it('실제 남은 수량만 정정 대상으로 제시하고 수량이 불명확할 때는 막는다', () => {
    const order: Order = { orderId: 'a1', side: 'BUY', symbol: '005930', orderType: 'LIMIT', timeInForce: 'DAY',
      quantity: 5, currency: 'KRW', status: 'PARTIAL', filledQuantity: 2 }
    expect(remainingShares(order)).toBe(3)
    for (const filledQuantity of [undefined, 0, NaN, -1, 0.5, 5, 6]) {
      expect(remainingShares({ ...order, filledQuantity })).toBeNull()
    }
    expect(remainingShares({ ...order, execution: { filledQuantity: 1, averageFilledPrice: 100 } })).toBeNull()
    for (const status of ['PENDING_REPLACE', 'PENDING_CANCEL', 'CANCELED', 'REPLACED', 'FILLED', 'CUSTOM']) {
      expect(remainingShares({ ...order, status })).toBeNull()
    }
  })
  it('호가 보정된 주문을 보여주되 확인 당시의 요청과 서버 확인 정보를 함께 보낸다', () => {
    expect(checkPreview(request, preview, now)).toBe(true)
    expect(requestedOrder(request, preview, status, now)).toEqual({ ...request, dry_run: false, preview_token: 'test-bound' })
  })
  it('시장, 종목, 방향, 수량, 통화나 주문 방식이 달라진 확인서는 전송하지 않는다', () => {
    for (const changed of [
      { market: 'US' }, { side: 'SELL' }, { symbol: '000660' }, { quantity: 3 }, { order_type: 'MARKET' },
    ] as Partial<OrderRequest>[]) {
      expect(requestedOrder({ ...request, ...changed }, preview, status, now)).toBeNull()
    }
    expect(checkPreview(request, { ...preview, checks: { ...preview.checks, currency: 'USD' } }, now)).toBe(false)
    expect(checkPreview(request, { ...preview, dry_run: false }, now)).toBe(false)
    expect(checkPreview(request, { ...preview, preview_token: '' }, now)).toBe(false)
    expect(orderRequestKey(request)).not.toBe(orderRequestKey({ ...request, price: 70001 }))
    expect(orderRequestKey(request)).not.toBe(orderRequestKey({ ...request, confirm_high_value: true }))
  })
  it('잠금과 미리보기 만료, 일일 한도 소진을 전송 직전에도 다시 확인한다', () => {
    expect(isUnlocked(null, now)).toBe(false)
    expect(isUnlocked({ ...status, unlocked_until: 'invalid' }, now)).toBe(false)
    expect(isUnlocked(status, now + 30000)).toBe(false)
    expect(previewAlive(preview, now + 120000)).toBe(false)
    expect(requestedOrder(request, preview, { ...status, today_orders: 3 }, now)).toBeNull()
    expect(requestedOrder(request, preview, { ...status, unlocked: false }, now)).toBeNull()
    expect(requestedOrder(request, preview, { ...status, unlocked_until: new Date(now + 200000).toISOString() }, now + 121000)).toBeNull()
  })
  it('시장가 매수는 가격이 변할 수 있어 비율로 수량을 채울 때 현금과 건당 한도 중 작은 금액을 쓴다', () => {
    expect(orderBudget(5_000_000, status, 'KR')).toBe(1_000_000)
    expect(orderBudget(1000, status, 'US')).toBe(1000)
    expect(orderBudget(null, status, 'US')).toBeNull()
    expect(orderBudget(500, null, 'US')).toBeNull()
  })
  it('잘못된 수량, 가격과 주문 확인 금액을 전송하지 않는다', () => {
    for (const quantity of [0, Number.MAX_VALUE, NaN, 1.5]) expect(validateTicket({ ...request, quantity })).toBe(false)
    expect(validateTicket({ ...request, price: 0 })).toBe(false)
    expect(checkPreview(request, { ...preview, checks: { ...preview.checks, estimated_value: NaN } }, now)).toBe(false)
    expect(checkPreview(request, { ...preview, checks: { ...preview.checks, current_price: 0 } }, now)).toBe(false)
    expect(checkPreview(request, { ...preview, payload: { ...preview.payload, price: '69000' },
      checks: { ...preview.checks, estimated_value: 138000, price: 69000 } }, now)).toBe(false)
  })
})
