import type { PendingApprovalOrder } from '../../api/autotrade'
import type { Market } from '../../api/types'

export function approvalTime(iso: string) {
  return new Date(iso).toLocaleTimeString('ko-KR', {
    hour: '2-digit', minute: '2-digit', hourCycle: 'h23', timeZone: 'Asia/Seoul',
  })
}

export function approvalWarning(sent: number, total: number) {
  if (sent >= total) return ''
  return `승인한 ${total}건 중 ${sent}건의 전송이 확인됐습니다. 다시 주문하기 전에 실행 로그와 증권사 주문 내역에서 사유와 체결 여부를 확인하세요.`
}

export function ApprovalDetails({ order, market }: { order: PendingApprovalOrder; market: Market }) {
  const trigger = order.price_trigger
  const details: string[] = []
  if (trigger && trigger.direction !== 'market') {
    const price = trigger.level.toLocaleString('ko-KR', { maximumFractionDigits: 6 })
    const condition = trigger.direction === 'at_or_above' ? '이상' : '이하'
    details.push(`승인할 때 ${price}${market === 'KR' ? '원' : ' USD'} ${condition}이면 시장가로 전송`)
  }
  if (order.side === 'BUY' && order.signal_expires_at) {
    details.push(`매수 신호는 한국 시간 ${approvalTime(order.signal_expires_at)} 전에만 유효`)
  }
  return details.length ? <div className="muted small">{details.join(' · ')}</div> : null
}
