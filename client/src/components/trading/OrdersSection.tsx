import { useCallback, useEffect, useRef, useState } from 'react'
import { ORDER_STATUS, tradingApi, type Order, type TradingStatus } from '../../api/trading'
import { priceFormatter } from '../chart/format'
import { useMarketResource } from '../../hooks/useMarketResource'
import { isUnlocked, roundQuote } from '../../lib/orderGuard'
import UnlockBar from './UnlockBar'

const time = (raw: string | undefined) => {
  if (!raw) return '-'
  const d = new Date(raw)
  if (Number.isNaN(d.getTime())) return raw
  return d.toLocaleString('ko-KR', { month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit', hour12: false })
}

/** Open orders (modify/cancel) and recent filled/cancelled orders. */
export default function OrdersSection({ nameOf, revision }: { nameOf: (symbol: string) => string; revision: number }) {
  const [status, setStatus] = useState<'OPEN' | 'CLOSED'>('OPEN')
  const [trading, setTrading] = useState<TradingStatus | null>(null)
  const [action, setAction] = useState('')
  const pending = useRef(false)
  const [busy, setBusy] = useState(false)
  const read = useCallback((signal: AbortSignal) => tradingApi.orders(status, signal).then(r => r.items), [status])
  const { data: items, error, loading, reload } = useMarketResource(status, read)

  useEffect(() => { if (revision > 0) reload() }, [revision, reload])
  useEffect(() => { setAction('') }, [status])

  const act = async (o: Order, fn: () => Promise<unknown>) => {
    if (pending.current) return
    pending.current = true
    setBusy(true)
    setAction('')
    try {
      await fn()
      setAction(`${o.symbol} 주문 변경을 요청했습니다. 증권사 주문 내역을 확인하세요.`)
    } catch (e) {
      setAction(e instanceof Error ? e.message : '처리 결과를 알 수 없습니다. 증권사 주문 내역을 확인하세요.')
    } finally {
      pending.current = false
      setBusy(false)
      window.dispatchEvent(new Event('mt:order-sent'))
    }
  }

  const modify = (o: Order) => {
    if (!isUnlocked(trading) || !['KRW', 'USD'].includes(o.currency)) return
    const unit = o.currency === 'KRW' ? '원' : '달러'
    const raw = prompt(`${o.symbol} 새 지정가 (${unit})`, String(o.price ?? ''))?.trim()
    if (!raw) return
    const price = roundQuote(o.currency === 'KRW' ? 'KR' : 'US', Number(raw))
    if (!/^\d+(?:\.\d+)?$/.test(raw) || !Number.isFinite(price) || price <= 0) {
      setAction('0보다 큰 가격을 숫자로 입력하세요.')
      return
    }
    if (!confirm(`${o.symbol} ${o.side === 'BUY' ? '매수' : '매도'} 주문의 남은 수량을 ${price}${unit}으로 정정할까요?\n호가 단위를 반영한 실제 전송 가격입니다.`)) return
    if (!isUnlocked(trading)) return setAction('거래 잠금이 다시 설정되었습니다.')
    void act(o, () => tradingApi.modify(o.orderId, { price, order_type: 'LIMIT' }))
  }

  return (
    <>
      <div className="account-head">
        <h4>주문 내역</h4>
        <div className="tabs">
          {(['OPEN', 'CLOSED'] as const).map((s) => (
            <button
              key={s}
              className={status === s ? 'active' : ''}
              title={s === 'OPEN' ? '아직 체결되지 않고 호가창에 대기 중인 주문을 확인하고 가격 정정이나 취소를 합니다' : '최근 30일 동안 체결되었거나 취소된 일반 주문 내역을 확인합니다'}
              onClick={() => setStatus(s)}
            >
              {s === 'OPEN' ? '미체결' : '체결·취소 (30일)'}
            </button>
          ))}
        </div>
        <div className="spacer" />
        <UnlockBar onChange={setTrading} />
      </div>
      {error && <p className="error small">{error}{items && ' 이전 내역입니다.'}</p>}
      {action && <p role="status" className="small">{action}</p>}
      <div className="trades-wrap">
        <table className="trades left-first cards">
          <thead>
            <tr><th>종목</th><th>주문 시각</th><th>구분</th><th>가격</th><th>수량</th><th>체결</th><th>상태</th><th /></tr>
          </thead>
          <tbody>
            {items?.map((o) => {
              const fmt = priceFormatter(o.currency === 'KRW' ? 'KR' : 'US')
              const open = status === 'OPEN' && !error && !['PENDING_CANCEL', 'PENDING_REPLACE', 'CANCELED', 'FILLED', 'REJECTED'].includes(o.status)
              const filledQty = o.execution?.filledQuantity ?? o.filledQuantity ?? 0
              const filledPx = o.execution?.averageFilledPrice ?? o.averageFilledPrice
              return (
                <tr key={o.orderId}>
                  <td className="card-title"><b>{nameOf(o.symbol)}</b> <span className="muted small">{o.symbol}</span></td>
                  <td data-label="주문 시각" className="muted">{time(o.orderedAt || o.createdAt)}</td>
                  <td data-label="구분" className={o.side === 'BUY' ? 'up' : 'down'}>{o.side === 'BUY' ? '매수' : '매도'} {o.orderType === 'MARKET' ? '시장가' : '지정가'}</td>
                  <td data-label="가격">{o.price != null ? fmt(o.price) : '-'}</td>
                  <td data-label="수량">{o.quantity.toLocaleString()}</td>
                  <td data-label="체결">{filledQty > 0 ? `${filledQty.toLocaleString()}주${filledPx != null && filledPx > 0 ? ' · ' + fmt(filledPx) : ' · 체결가 확인 중'}` : '-'}</td>
                  <td data-label="상태">{ORDER_STATUS[o.status] ?? o.status}</td>
                  <td className="card-actions">
                    {open && o.orderType === 'LIMIT' && (
                      <button className="link" title="아직 체결되지 않은 지정가 주문의 희망 가격을 변경합니다 (거래 잠금 해제 필요)" disabled={busy || !isUnlocked(trading)} onClick={() => modify(o)}>정정</button>
                    )}
                    {open && (
                      <button className="link danger-link" title="아직 체결되지 않고 대기 중인 이 주문을 취소합니다" disabled={busy} onClick={() => confirm(`${o.symbol} 주문 ${o.orderId}의 미체결 수량을 취소할까요?`) && act(o, () => tradingApi.cancel(o.orderId))}>취소</button>
                    )}
                  </td>
                </tr>
              )
            })}
            {loading && !items && <tr><td colSpan={8} className="muted">주문 내역을 확인하는 중입니다.</td></tr>}
            {items && !items.length && !error && <tr><td colSpan={8} className="muted">{status === 'OPEN' ? '미체결 주문이 없습니다.' : '최근 30일 주문이 없습니다.'}</td></tr>}
          </tbody>
        </table>
      </div>
    </>
  )
}
