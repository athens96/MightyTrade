import { useRef, useState, type FormEvent } from 'react'
import { accountApi, type OcoResponse } from '../../api/account'
import { ApiError } from '../../api/client'
import type { Market } from '../../api/types'
import { priceFormatter } from '../chart/format'

import type { OcoHolding } from '../../lib/accountSummary'
import { useDeadline } from '../../hooks/useDeadline'
import { checkOco, localExpiry, ocoRequest } from '../../lib/ocoGuard'
import { roundQuote } from '../../lib/orderGuard'

/** Take-profit / stop-loss bracket (Toss OCO) on a holding. Preview (dry run) first; sending needs confirm + OTP. */
export default function OcoDialog({ holding, onClose, onDone }: { holding: OcoHolding; onClose: () => void; onDone: (id: string) => void }) {
  const market: Market = holding.currency === 'KRW' ? 'KR' : 'US'
  const fmt = priceFormatter(market)
  const cur = holding.lastPrice
  const r = (v: number, mode: 'round' | 'floor' = 'round') => roundQuote(market, v, mode)
  const inDays = (d: number) => localExpiry(market, d)
  const [qty, setQty] = useState(Math.floor(holding.quantity))
  const [tpTrigger, setTpTrigger] = useState(r(cur * 1.1))
  const [tpPrice, setTpPrice] = useState(r(cur * 1.1))
  const [slTrigger, setSlTrigger] = useState(r(cur * 0.95))
  const [slPrice, setSlPrice] = useState(r(cur * 0.95 * 0.99, 'floor'))
  const [expire, setExpire] = useState(inDays(30))
  const [highValue, setHighValue] = useState(false)
  const [needHighValue, setNeedHighValue] = useState(false)
  const [preview, setPreview] = useState<OcoResponse | null>(null)
  const [confirmed, setConfirmed] = useState(false)
  const [otp, setOtp] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')

  const pending = useRef(false)
  const clearPreview = () => {
    setPreview(null)
    setOtp('')
    setConfirmed(false)
  }
  useDeadline(preview?.preview_expires_at ? preview.preview_expires_at * 1000 : null, () => {
    if (pending.current) return
    clearPreview()
    setError('미리보기 시간이 지났습니다. 감시 가격과 주문 가격을 다시 확인하세요.')
  })

  const req = () => ({
    market, symbol: holding.symbol, quantity: qty, expire_date: expire, confirm_high_value: highValue,
    take_profit: { trigger: tpTrigger, price: tpPrice }, stop_loss: { trigger: slTrigger, price: slPrice },
  })
  const pct = (v: number) => `${v >= cur ? '+' : ''}${((v / cur - 1) * 100).toFixed(1)}%`
  const edit = <T,>(set: (v: T) => void) => (v: T) => {
    if (pending.current) return
    clearPreview()
    setError('')
    setHighValue(false)
    set(v)
  }

  const run = async (e: FormEvent, live: boolean) => {
    e.preventDefault()
    if (pending.current || (preview && !live)) return
    const request = req()
    if (!Number.isSafeInteger(qty) || qty <= 0 || qty > holding.quantity ||
        ![tpTrigger, tpPrice, slTrigger, slPrice].every(n => Number.isFinite(n) && n > 0) ||
        !expire || expire < inDays(0) || expire > inDays(365)) {
      setError('보유 수량 안에서 정수로 입력하고, 양수인 가격과 유효한 만료일을 확인하세요.')
      return
    }
    const body = live ? ocoRequest(request, preview, confirmed, otp) : { ...request, dry_run: true }
    if (!body) {
      clearPreview()
      setError('미리보기와 확인 상태를 다시 점검하세요.')
      return
    }
    pending.current = true
    setBusy(true)
    setError('')
    try {
      const res = await accountApi.oco(body)
      if (live) {
        if (res.dry_run !== false || !res.result?.conditionalOrderId ||
          res.payload?.clientOrderId !== preview?.payload.clientOrderId) throw new Error('접수 번호를 확인할 수 없습니다.')
        onDone(res.result.conditionalOrderId)
        onClose()
      } else {
        if (!checkOco(request, res)) throw new Error('주문 조건을 확인할 수 없습니다. 새로고침 후 다시 확인하세요.')
        setPreview(res)
      }
    } catch (err) {
      clearPreview()
      if (err instanceof ApiError && err.code === 'confirm_high_value_required') setNeedHighValue(true)
      const inspect = live && (!(err instanceof ApiError) || err.status >= 500
        || ['order_unconfirmed', 'order_already_submitted', 'order_id_conflict'].includes(err.code))
      setError(inspect ? '등록 결과가 불분명합니다. 다시 보내기 전에 증권사 조건 주문과 계좌의 전송 기록을 확인하세요.'
        : err instanceof Error ? err.message : '조건 주문 확인 실패')
    } finally {
      pending.current = false
      if (live) window.dispatchEvent(new Event('mt:order-sent'))
      setOtp('')
      setBusy(false)
    }
  }

  const num = (label: string, value: number, set: (v: number) => void, hint?: string, tip?: string) => (
    <label title={tip}>
      <span>{label} {hint && <span className="muted small">{hint}</span>}</span>
      <input type="number" step={set === setQty ? 1 : 'any'} min={set === setQty ? 1 : 0} required value={value} title={tip} onChange={(e) => edit(set)(Number(e.target.value))} />
    </label>
  )

  return (
    <div className="modal-backdrop" onMouseDown={(e) => !pending.current && e.target === e.currentTarget && onClose()}>
      <form className="modal" role="dialog" aria-modal="true" aria-labelledby="oco-title" onSubmit={(e) => run(e, false)}>
        <fieldset className="ticket-fields" disabled={busy}>
        <h3 id="oco-title">익절·손절 걸기 (OCO) · {holding.name}</h3>
        <p className="muted small">
          현재가 {fmt(cur)} · 보유 {holding.quantity.toLocaleString()}주 · 평균단가 {holding.averagePurchasePrice != null ? fmt(holding.averagePurchasePrice) : '—'}. 가격이 익절 감시가 이상이 되거나
          손절 감시가 이하가 되면 해당 지정가 매도를 요청합니다. 가격이 빠르게 움직이면 체결되지 않을 수 있습니다.
          처음 표시되는 가격은 계산 예시입니다. 실제 보낼 가격을 직접 확인하세요.
        </p>
        <div className="modal-grid">
          {num('수량', qty, setQty, undefined, '익절·손절 자동 감시를 걸어둘 주식 수량입니다 (보유 수량 이내)')}
          <label title="이 날짜까지 익절가나 손절가에 도달하지 않으면 조건주문이 자동 종료됩니다 (최대 1년)">
            <span>만료일 <span className="muted small">최대 1년</span></span>
            <input
              type="date"
              value={expire}
              min={inDays(0)}
              max={inDays(365)}
              title="이 날짜까지 익절가나 손절가에 도달하지 않으면 조건주문이 자동 종료됩니다 (최대 1년)"
              onChange={(e) => edit(setExpire)(e.target.value)}
            />
          </label>
          {num('익절 감시가', tpTrigger, setTpTrigger, pct(tpTrigger), '주가가 이 가격 이상으로 올라오면 수익 실현 매도 주문을 발동시킵니다')}
          {num('익절 주문가 (지정가)', tpPrice, setTpPrice, pct(tpPrice), '익절 감시가에 닿았을 때 실제로 거래소에 내보낼 매도 지정가입니다')}
          {num('손절 감시가', slTrigger, setSlTrigger, pct(slTrigger), '주가가 이 가격 이하로 내려가면 큰 손실을 막기 위해 손절 매도 주문을 발동시킵니다')}
          {num('손절 주문가 (지정가)', slPrice, setSlPrice, pct(slPrice), '손절 조건이 충족될 때 지정하는 매도 가격입니다. 이보다 낮아지면 팔리지 않을 수 있습니다.')}
        </div>
        {needHighValue && (
          <label className="check" title="1억 원 이상 큰 금액의 조건주문 실수를 막기 위한 확인 체크입니다">
            <input type="checkbox" checked={highValue} onChange={(e) => edit(setHighValue)(e.target.checked)} /> 1억 원 이상 고액 주문임을 확인합니다
          </label>
        )}

        {!preview && (
          <div className="modal-actions">
            <button type="button" title="입력한 내용을 취소하고 창을 닫습니다" onClick={onClose}>닫기</button>
            <button type="submit" disabled={busy} title="아직 실제 주문을 보내지 않고, 호가 단위 보정 결과와 예상 익절·손절 비율을 먼저 점검합니다">
              {busy ? '확인 중…' : '미리보기 (주문 전송 안 함)'}
            </button>
          </div>
        )}

        {preview && (
          <div className="oco-preview">
            <h4>토스증권에 보낼 내용</h4>
            <table className="metrics">
              <tbody>
                <tr><td>수량</td><td>{preview.payload.quantity}주 (매도 가능 {preview.checks.sellable_quantity}주)</td></tr>
                <tr><td>익절</td><td>{fmt(Number(preview.payload.first.triggerPrice))} 이상 → {fmt(Number(preview.payload.first.orderPrice))}에 매도 ({preview.checks.take_profit_pct >= 0 ? '+' : ''}{preview.checks.take_profit_pct.toFixed(1)}%)</td></tr>
                <tr><td>손절</td><td>{fmt(Number(preview.payload.second.triggerPrice))} 이하 → {fmt(Number(preview.payload.second.orderPrice))}에 매도 ({preview.checks.stop_loss_pct.toFixed(1)}%)</td></tr>
                <tr><td>만료일</td><td>{preview.payload.expireDate}</td></tr>
                <tr><td>확인 시점 현재가</td><td>{fmt(preview.checks.current_price)}</td></tr>
                <tr><td>현재 평가액</td><td>{fmt(preview.checks.order_value)}</td></tr>
                {preview.checks.largest_order_value != null && <tr><td>한도 계산 금액</td><td>{fmt(preview.checks.largest_order_value)}</td></tr>}
              </tbody>
            </table>
            <p className="muted small">호가 단위를 반영했습니다. 미리보기는 2분 동안 유효하며 아직 주문을 보내지 않았습니다.</p>
            <label className="check" title="위 미리보기 조건을 확인했으며 토스증권에 실제 조건주문을 등록한다는 최종 확인 체크입니다">
              <input type="checkbox" checked={confirmed} onChange={(e) => setConfirmed(e.target.checked)} />
              실제 주문이 토스증권에 전송되는 것을 확인합니다
            </label>
            <div className="modal-actions">
              <button type="button" title="전송하지 않고 창을 닫습니다" onClick={onClose}>닫기</button>
              <input className="otp-input" inputMode="numeric" maxLength={6} placeholder="OTP 6자리" value={otp}
                     title="스마트폰 인증 앱(Google Authenticator 등)에 표시된 6자리 OTP 숫자를 입력하세요"
                     onChange={(e) => setOtp(e.target.value.replace(/\D/g, ''))} />
              <button
                type="button"
                className="danger"
                disabled={busy || !confirmed || otp.length !== 6}
                title="위 확인 체크와 OTP 6자리 입력을 마치면 토스증권에 익절·손절 조건주문을 실제 전송합니다"
                onClick={(e) => run(e, true)}
              >
                {busy ? '전송 중…' : '실제 주문 전송'}
              </button>
            </div>
          </div>
        )}
        {error && <p className="error" role="alert">{error}</p>}
        </fieldset>
      </form>
    </div>
  )
}
