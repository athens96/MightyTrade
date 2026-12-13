import { useCallback, useEffect, useRef, useState } from 'react'
import { tradingApi, type TradingStatus } from '../../api/trading'
import { useDeadline } from '../../hooks/useDeadline'
import { isUnlocked } from '../../lib/orderGuard'

export default function UnlockBar({ onChange }: { onChange?: (s: TradingStatus | null) => void }) {
  const [status, setStatus] = useState<TradingStatus | null>(null)
  const [otp, setOtp] = useState('')
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const transaction = useRef(false)
  const revision = useRef(0)
  const callback = useRef(onChange)
  callback.current = onChange
  const apply = useCallback((next: TradingStatus | null) => {
    setStatus(next)
    callback.current?.(next)
  }, [])
  useDeadline(status?.unlocked_until ? Date.parse(status.unlocked_until) : null, () => {
    if (status) apply({ ...status, unlocked: false, unlocked_until: null })
  })

  const refresh = useCallback(async () => {
    if (transaction.current || document.hidden) return
    const version = ++revision.current
    try {
      const next = await tradingApi.status()
      if (version !== revision.current) return
      setError('')
      apply(next)
    } catch {
      if (version !== revision.current) return
      apply(null)
      setError('거래 잠금 상태를 확인할 수 없습니다.')
    }
  }, [apply])

  useEffect(() => {
    void refresh()
    const t = window.setInterval(refresh, 60_000)
    window.addEventListener('mt:order-sent', refresh)
    document.addEventListener('visibilitychange', refresh)
    return () => {
      revision.current++
      window.clearInterval(t)
      window.removeEventListener('mt:order-sent', refresh)
      document.removeEventListener('visibilitychange', refresh)
    }
  }, [refresh])

  const update = async (lock: boolean) => {
    if (transaction.current || (!lock && otp.length !== 6)) return
    transaction.current = true
    const version = ++revision.current
    setBusy(true)
    setError('')
    if (lock && status) apply({ ...status, unlocked: false, unlocked_until: null })
    try {
      const next = await (lock ? tradingApi.lock() : tradingApi.unlock(otp))
      if (version === revision.current) apply(next)
    } catch (e) {
      if (version !== revision.current) return
      if (lock) apply(null)
      setError(e instanceof Error ? e.message : '거래 잠금 변경 실패')
    } finally {
      transaction.current = false
      if (version === revision.current) {
        setOtp('')
        setBusy(false)
      }
    }
  }

  if (!status) return <div className="unlock-bar">
    <span>{error || '거래 잠금 확인 중…'}</span>
    {error && <button type="button" className="link" onClick={refresh}>다시 확인</button>}
  </div>
  const until = status.unlocked_until ? new Date(status.unlocked_until).toLocaleTimeString('ko-KR', {
    timeZone: 'Asia/Seoul', hour: '2-digit', minute: '2-digit', hourCycle: 'h23',
  }) : ''
  return (
    <div className={`unlock-bar ${isUnlocked(status) ? 'on' : ''}`}>
      {isUnlocked(status) ? (
        <>
          <span>🔓 거래 가능 ~{until} (한국)</span>
          <button type="button" className="link" title="즉시 거래 잠금 상태로 되돌립니다" disabled={busy} onClick={() => update(true)}>잠그기</button>
        </>
      ) : (
        <>
          <span>🔒 거래 잠김</span>
          <input className="otp-input" aria-label="거래 잠금 해제 OTP" inputMode="numeric" maxLength={6} placeholder="OTP" value={otp} disabled={busy}
            title="스마트폰 인증 앱에 표시된 6자리 일회용 숫자를 입력하세요"
            onChange={e => setOtp(e.target.value.replace(/\D/g, ''))}
            onKeyDown={e => { if (e.key === 'Enter') { e.preventDefault(); void update(false) } }} />
          <button type="button" disabled={busy || otp.length !== 6}
            title={`OTP 6자리를 확인해 ${status.limits.unlock_minutes}분 동안 실제 매수·매도·정정 주문을 보낼 수 있도록 잠금을 풉니다`}
            onClick={() => update(false)}>{status.limits.unlock_minutes}분 해제</button>
        </>
      )}
      <span className="muted small" title="전송 중이거나 접수 확인이 필요한 주문도 일일 한도에 포함됩니다.">오늘 {status.today_orders}/{status.limits.max_orders_per_day}건</span>
      {error && <span className="error small" role="alert">{error}</span>}
    </div>
  )
}
