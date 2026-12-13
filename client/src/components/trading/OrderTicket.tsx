import { useEffect, useRef, useState } from 'react'
import { Link } from 'react-router-dom'
import { accountApi } from '../../api/account'
import { ApiError } from '../../api/client'
import { tradingApi, type OrderPreview, type OrderRequest, type OrderType, type Side, type TradingStatus } from '../../api/trading'
import type { Market } from '../../api/types'
import { useDeadline } from '../../hooks/useDeadline'
import { useMarketResource } from '../../hooks/useMarketResource'
import { accountDestination, checkPreview, destinationLabel, isUnlocked, orderBudget, orderRequestKey, requestedOrder, validateTicket } from '../../lib/orderGuard'
import { priceFormatter } from '../chart/format'
import UnlockBar from './UnlockBar'

interface Props {
  market: Market
  symbol: string
  name?: string
  lastPrice: number | null
  pickedPrice: { price: number } | null // set when a price in the orderbook is clicked
}

/** Manual order: preview (server-side checks, nothing sent) -> send (needs the OTP trading unlock). */
export default function OrderTicket({ market, symbol, name, lastPrice, pickedPrice }: Props) {
  const fmt = priceFormatter(market)
  const [side, setSide] = useState<Side>('BUY')
  const [type, setType] = useState<OrderType>('LIMIT')
  const [price, setPrice] = useState<number>(lastPrice ?? 0)
  const priceDirtyRef = useRef(false)
  const [qty, setQty] = useState(1)
  const [highValue, setHighValue] = useState(false)
  const [review, setReview] = useState<{ key: string; result: OrderPreview } | null>(null)
  const [status, setStatus] = useState<TradingStatus | null>(null)
  const [large, setLarge] = useState(false)
  const [busy, setBusy] = useState(false)
  const [msg, setMsg] = useState<{ ok: boolean; text: string; inspect?: boolean } | null>(null)
  const pending = useRef(false)
  const version = useRef(0)
  const { data: account, error: accountError, reload } = useMarketResource(`${market}:${symbol}`, accountApi.summary)
  const currency = market === 'KR' ? 'KRW' : 'USD'
  const cash = !accountError ? account?.buying_power?.[currency] ?? null : null
  const held = !accountError && account?.holdings?.items
    ? account.holdings.items.find(i => i.symbol === symbol && i.currency === currency)?.quantity ?? 0 : null
  const budget = orderBudget(cash, status, market)
  const request: OrderRequest = {
    market, symbol, side, order_type: type, quantity: qty, confirm_high_value: highValue,
    ...(type === 'LIMIT' ? { price } : {}),
  }
  const key = orderRequestKey(request)
  const preview = review?.key === key ? review.result : null
  const connected = accountError ? null : accountDestination(account)
  const mismatch = !!preview && !!connected && connected !== preview.destination
  const destination = preview?.destination ?? connected
  useDeadline(preview?.preview_expires_at ? preview.preview_expires_at * 1000 : null, () => {
    if (pending.current) return
    setReview(null)
    setMsg({ ok: false, text: '미리보기 시간이 지났습니다. 가격과 수량을 다시 확인하세요.' })
  })

  useEffect(() => {
    window.addEventListener('mt:order-event', reload)
    return () => {
      version.current++
      window.removeEventListener('mt:order-event', reload)
    }
  }, [reload])

  useEffect(() => {
    if (!priceDirtyRef.current && !busy && !preview && lastPrice && lastPrice > 0) setPrice(lastPrice)
  }, [lastPrice, busy, preview])

  useEffect(() => {
    if (!pickedPrice || pending.current) return
    priceDirtyRef.current = true
    setPrice(pickedPrice.price)
    setType('LIMIT')
    setReview(null)
    setHighValue(false)
    setMsg(null)
  }, [pickedPrice])

  const changed = <T,>(set: (v: T) => void) => (v: T) => {
    if (pending.current) return
    version.current++
    setHighValue(false)
    set(v)
    setReview(null)
    setMsg(null)
  }
  const unitPrice = type === 'LIMIT' ? price : lastPrice ?? 0
  const pct = (p: number) => {
    const n = side === 'BUY' ? Math.floor(((budget ?? 0) * p) / (unitPrice * 1.005)) : Math.floor((held ?? 0) * p)
    if (Number.isSafeInteger(n)) changed(setQty)(Math.max(n, 0))
  }

  const send = async (live: boolean) => {
    if (pending.current || !validateTicket(request)) return
    if (live && mismatch) {
      setReview(null)
      setMsg({ ok: false, text: '계좌가 바뀌었습니다. 연결한 계좌를 다시 확인하세요.' })
      return
    }
    const body = live ? requestedOrder(request, preview, status) : { ...request, dry_run: true }
    if (!body) {
      setReview(null)
      setMsg({ ok: false, text: '미리보기, 거래 잠금, 주문 한도를 다시 확인하세요.' })
      return
    }
    const revision = ++version.current
    pending.current = true
    priceDirtyRef.current = true
    setBusy(true)
    setMsg(null)
    try {
      const r = await tradingApi.order(body)
      if (revision !== version.current) return
      if (live) {
        if (r.dry_run !== false || r.destination !== preview?.destination || !r.result?.orderId || r.payload?.clientOrderId !== preview?.payload.clientOrderId) {
          throw new Error('접수 번호를 확인할 수 없습니다.')
        }
        setReview(null)
        setHighValue(false)
        setMsg({ ok: true, text: `주문 접수됨 (${r.result.orderId}). 체결 여부는 계좌에서 확인하세요.`, inspect: true })
        reload()
      } else {
        if (!checkPreview(request, r)) throw new Error('주문 확인 정보를 검증하지 못했습니다. 새로고침 후 다시 확인하세요.')
        setReview({ key, result: r })
      }
    } catch (e) {
      if (revision !== version.current) return
      setReview(null)
      if (e instanceof ApiError && e.code === 'confirm_high_value_required') {
        setHighValue(false)
        setLarge(true)
      }
      const inspect = live && (!(e instanceof ApiError) || e.status >= 500
        || ['order_unconfirmed', 'order_already_submitted', 'order_id_conflict'].includes(e.code))
      const message = e instanceof Error ? e.message : '주문 확인에 실패했습니다.'
      setMsg({ ok: false, text: inspect ? '다시 주문하기 전에 증권사 주문 내역과 계좌의 전송 기록을 확인하세요.' : message, inspect })
    } finally {
      pending.current = false
      if (live) window.dispatchEvent(new Event('mt:order-sent'))
      if (revision === version.current) setBusy(false)
    }
  }

  const est = preview?.checks.estimated_value ?? qty * unitPrice
  const canSend = !mismatch && requestedOrder(request, preview, status) !== null
  const remaining = status ? Math.max(0, status.limits.max_orders_per_day - status.today_orders) : null
  return (
    <div className="ticket">
      <UnlockBar onChange={setStatus} />
      {destination && <div className={destination === 'kiwoom_mock' ? 'muted small' : 'warn-text small'}>
        <b>{destinationLabel(destination)}</b> · {destination === 'kiwoom_mock' ? '모의 계좌로 보냅니다.' : '실제 계좌로 보냅니다.'}
      </div>}
      {mismatch && <p className="error small" role="alert">잔고를 조회한 계좌와 주문 대상이 다릅니다. 새로고침 후 다시 확인하세요.</p>}
      {accountError && <p className="error small" role="status">잔고 조회 실패 · <button type="button" className="link" onClick={reload}>다시 조회</button></p>}
      <fieldset className="ticket-fields" disabled={busy}>
      <div className="seg">
        <button className={side === 'BUY' ? 'buy active' : ''} title="주식을 새로 사들이는 주문입니다" onClick={() => changed(setSide)('BUY')}>매수</button>
        <button className={side === 'SELL' ? 'sell active' : ''} title="보유 중인 주식을 파는 주문입니다" onClick={() => changed(setSide)('SELL')}>매도</button>
      </div>
      <div className="seg small-seg">
        <button className={type === 'LIMIT' ? 'active' : ''} title="내가 직접 정한 가격 이하(매수) 또는 이상(매도)에서만 체결되도록 안전하게 가격을 지정합니다" onClick={() => changed(setType)('LIMIT')}>지정가</button>
        <button className={type === 'MARKET' ? 'active' : ''} title="가격을 지정하지 않습니다. 실제 체결 가격과 수량은 예상과 다를 수 있습니다." onClick={() => changed(setType)('MARKET')}>시장가</button>
      </div>
      <label title={type === 'LIMIT' ? '원하는 1주 주문 가격을 입력하거나 위 호가창의 가격 줄을 클릭해 자동 입력합니다' : '가격을 지정하지 않으며 실제 체결 가격과 수량은 시세에 따라 달라질 수 있습니다'}>
        <span>가격 {type === 'LIMIT' ? <span className="muted small">· 호가를 누르면 입력돼요</span> : <span className="muted small">· 시장가 (현재 {lastPrice ? fmt(lastPrice) : '-'})</span>}</span>
        <input type="number" step="any" value={type === 'LIMIT' ? price : ''} disabled={type === 'MARKET'}
               title={type === 'LIMIT' ? '원하는 1주 주문 가격을 입력하거나 위 호가창의 가격 줄을 클릭해 자동 입력합니다' : '시장가 주문은 가격을 입력하지 않습니다'}
               onChange={(e) => { priceDirtyRef.current = true; changed(setPrice)(Number(e.target.value)) }} />
      </label>
      <label title="사고팔 주식 수량(주 단위)을 입력합니다">
        <span>수량 <span className="muted small">· {side === 'BUY' ? `매수 가능 ${cash != null ? fmt(cash) : '-'}` : `보유 ${held?.toLocaleString() ?? '미확인'}주`}</span></span>
        <input type="number" min={1} step={1} value={qty} title="사고팔 주식 수량(주 단위)을 입력합니다" onChange={(e) => changed(setQty)(Math.max(0, Math.floor(Number(e.target.value))))} />
      </label>
      <div className="seg pct">
        {[0.1, 0.25, 0.5, 1].map((p) => (
          <button
            key={p}
            disabled={side === 'BUY' ? !budget || !(unitPrice > 0) : !held}
            title={side === 'BUY' ? `현금과 건당 한도 중 작은 금액의 ${p * 100}%에서 가격 변동 여유 0.5%를 두고 계산합니다.` : `현재 보유 수량의 ${p * 100}%를 자동 계산해 채웁니다`}
            onClick={() => pct(p)}
          >
            {p * 100}%
          </button>
        ))}
      </div>
      </fieldset>
      {status && <div className="ticket-sum small muted">건당 한도 {fmt(market === 'KR' ? status.limits.max_order_krw : status.limits.max_order_usd)} {currency} · 오늘 {remaining}건 남음</div>}
      <div className="ticket-sum small">
        <span className="muted">예상 금액</span>
        <b>{est > 0 && Number.isFinite(est) ? fmt(est) : '—'} {market === 'KR' ? '원' : 'USD'}</b>
      </div>
      {preview && (
        <div className="ticket-preview small">
          <div><b>{name ?? symbol}</b> {side === 'BUY' ? '매수' : '매도'} {preview.payload.quantity}주 · {type === 'LIMIT' ? `${fmt(Number(preview.payload.price))} 지정가` : '시장가'}</div>
          <div>증권사 확인 시세 {fmt(preview.checks.current_price)} {currency}</div>
          {lastPrice != null && lastPrice !== preview.checks.current_price && <div className="warn-text">차트 가격과 다릅니다. 시세 시점과 주문 가격을 확인하세요.</div>}
          {type === 'MARKET' && <div className="muted">시장가 주문은 표시 가격과 다르게 체결될 수 있습니다.</div>}
          {preview.warnings.map((w) => <div key={w} className="warn-text">⚠ {w}</div>)}
          {type === 'LIMIT' && Number(preview.payload.price) !== price &&
            <div className="warn-text">호가 단위에 맞춰 주문 가격을 {fmt(Number(preview.payload.price))} {currency}로 조정했습니다.</div>}
          <div className="muted">미전송 · 2분 뒤 이 미리보기는 만료됩니다.</div>
          <button type="button" className="link" disabled={busy} onClick={() => setReview(null)}>입력으로 돌아가기</button>
        </div>
      )}
      {large && (
        <label className="check small" title="1억 원 이상 큰 금액의 주문 실수를 막기 위한 최종 확인 체크입니다"><input type="checkbox" disabled={busy} checked={highValue} onChange={(e) => changed(setHighValue)(e.target.checked)} /> 1억 원 이상 고액 주문 확인</label>
      )}
      {!preview ? (
        <button
          className="ticket-go"
          disabled={busy || !validateTicket(request)}
          title="아직 실제 주문을 보내지 않고, 잔고·호가 단위·상하한가·장 운영 여부를 먼저 안전하게 점검합니다"
          onClick={() => send(false)}
        >
          {busy ? '확인 중…' : '주문 확인'}
        </button>
      ) : (
        <button
          className={`ticket-go ${side === 'BUY' ? 'buy' : 'sell'}`}
          disabled={busy || !canSend}
          title={isUnlocked(status) ? '확인한 주문을 연결된 증권사로 전송합니다' : '주문하려면 위에서 거래 잠금을 먼저 해제하세요'}
          onClick={() => send(true)}
        >
          {busy ? '전송 중…' : !isUnlocked(status) ? '먼저 OTP로 거래 잠금을 해제하세요' : mismatch ? '연결 계좌 확인 필요' : !canSend ? '주문 한도·유효 시간을 확인하세요' : `${destination === 'kiwoom_mock' ? '모의' : '실거래'} ${side === 'BUY' ? '매수' : '매도'} 주문 전송`}
        </button>
      )}
      {msg && <p className={msg.ok ? 'ok small' : 'error small'} role="status">{msg.text} {msg.inspect && <Link className="ext-link" to="/account">계좌 확인</Link>}</p>}
    </div>
  )
}
