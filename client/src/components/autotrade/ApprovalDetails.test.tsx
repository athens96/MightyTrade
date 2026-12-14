import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import type { PendingApprovalOrder } from '../../api/autotrade'
import { ApprovalDetails, approvalWarning } from './ApprovalDetails'

const order: PendingApprovalOrder = {
  symbol: '005930', side: 'BUY', kind: 'market', qty: 1, signal_price: 10600,
  level: null, reason: '', text: '', signal_expires_at: '2026-12-14T00:35:00Z',
  price_trigger: { direction: 'at_or_above', level: 10500 },
}
const label = (o: PendingApprovalOrder) => renderToStaticMarkup(<ApprovalDetails order={o} market="KR" />)

describe('반자동 분봉 주문의 승인 조건', () => {
  it('매수 때 확인할 가격과 개별 매수 신호의 만료 시각을 표시한다', () => {
    expect(label(order)).toContain('10,500원 이상')
    expect(label(order)).toContain('09:35')
    expect(label(order)).toContain('시장가')
  })
  it('매도 조건과 매수 만료를 구분한다', () => {
    const html = label({ ...order, side: 'SELL', price_trigger: { direction: 'at_or_below', level: 9900 } })
    expect(html).toContain('9,900원 이하')
    expect(html).not.toContain('09:35')
  })
  it('기존 지정가와 조건 없는 주문에 새로운 조건을 붙이지 않는다', () => {
    expect(label({ ...order, price_trigger: undefined, signal_expires_at: undefined })).toBe('')
    expect(label({ ...order, price_trigger: { direction: 'market' }, signal_expires_at: null })).toBe('')
  })
  it('일부 주문만 전송됐을 때 재주문 전에 내역 확인을 안내한다', () => {
    expect(approvalWarning(1, 2)).toContain('2건 중 1건')
    expect(approvalWarning(0, 1)).toContain('주문 내역')
    expect(approvalWarning(2, 2)).toBe('')
  })
})
