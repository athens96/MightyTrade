import { describe, expect, it } from 'vitest'
import type { OcoRequest, OcoResponse } from '../api/account'
import { checkOco, localExpiry, ocoRequest } from './ocoGuard'
import { roundQuote } from './orderGuard'

const now = Date.parse('2026-12-13T01:00:00Z')
const request: OcoRequest = { market: 'KR', symbol: '005930', quantity: 2, expire_date: '2027-01-12',
  take_profit: { trigger: 77040, price: 76960 }, stop_loss: { trigger: 66500, price: 65870 } }
const response: OcoResponse = {
  dry_run: true, preview_token: 'mock', preview_expires_at: now / 1000 + 120,
  payload: { type: 'OCO', orderType: 'LIMIT', clientOrderId: 'b'.repeat(32), symbol: '005930', quantity: '2', expireDate: '2027-01-12',
    first: { orderSide: 'SELL', triggerPrice: '77000', orderPrice: '77000' },
    second: { orderSide: 'SELL', triggerPrice: '66500', orderPrice: '65800' } },
  checks: { current_price: 70000, order_value: 140000, sellable_quantity: 2, largest_order_value: 154000,
    take_profit_pct: 10, stop_loss_pct: -5 },
}
describe('보유 주식의 매도 조건 확인', () => {
  it('시장의 날짜를 기준으로 윤년, 연말, 서머타임을 지난다', () => {
    expect(localExpiry('US', 0, now)).toBe('2026-12-12')
    expect(localExpiry('KR', 30, now)).toBe('2027-01-12')
    expect(localExpiry('US', 1, Date.parse('2028-02-28T14:00:00Z'))).toBe('2028-02-29')
    expect(localExpiry('US', 1, Date.parse('2026-03-08T04:30:00Z'))).toBe('2026-03-08')
  })
  it('원화 호가, 1달러 미만, 소수점 계산의 반올림을 서버와 맞춘다', () => {
    expect(roundQuote('KR', 71250)).toBe(71300)
    expect(roundQuote('KR', 71880, 'floor')).toBe(71800)
    expect(roundQuote('US', 0.25275)).toBe(0.2528)
    expect(roundQuote('US', 1.005)).toBe(1.01)
    expect(roundQuote('US', 4.35, 'floor')).toBe(4.35)
  })
  it('조정된 두 매도 조건과 보유 수량, 만료일을 확인한다', () => {
    expect(checkOco(request, response, now)).toBe(true)
    expect(checkOco({ ...request, expire_date: '2027-01-13' }, response, now)).toBe(false)
    expect(checkOco({ ...request, quantity: 2.5 }, response, now)).toBe(false)
    expect(checkOco({ ...request, stop_loss: { ...request.stop_loss, price: 65900 } }, response, now)).toBe(false)
    expect(checkOco(request, { ...response, checks: { ...response.checks, sellable_quantity: 1 } }, now)).toBe(false)
    expect(checkOco(request, { ...response, payload: { ...response.payload, symbol: '000660' } }, now)).toBe(false)
    expect(checkOco(request, { ...response, payload: { ...response.payload, clientOrderId: '' } }, now)).toBe(false)
  })
  it('미리보기 만료, 미확인 또는 코드 누락은 실제 요청을 만들지 않는다', () => {
    expect(ocoRequest(request, response, true, '000000', now)?.preview_token).toBe('mock')
    expect(ocoRequest(request, response, true, '000000', now + 120000)).toBeNull()
    expect(ocoRequest(request, response, false, '000000', now)).toBeNull()
    expect(ocoRequest(request, response, true, '', now)).toBeNull()
  })
})
