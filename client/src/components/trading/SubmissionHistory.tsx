import { useCallback, useEffect, useState } from 'react'
import { tradingApi, type Submission } from '../../api/trading'
import { useMarketResource } from '../../hooks/useMarketResource'
import { destinationLabel } from '../../lib/orderGuard'
import { priceFormatter } from '../chart/format'

const labels: Record<Submission['status'], string> = {
  accepted: '접수 확인', pending: '전송 중', unconfirmed: '확인 필요', rejected: '거절', legacy: '이전 기록',
}
const kind: Record<Submission['kind'], string> = { order: '일반', conditional_single: '단일 조건', conditional_oco: '익절·손절' }
const pending = (s: Submission) => s.status === 'pending' || s.status === 'unconfirmed'
const dateFormat = new Intl.DateTimeFormat('ko-KR', { timeZone: 'Asia/Seoul', month: '2-digit', day: '2-digit',
  hour: '2-digit', minute: '2-digit', second: '2-digit', hourCycle: 'h23' })

function Receipt({ row }: { row: Submission }) {
  const at = row.created_at ? Date.parse(row.created_at) : NaN
  const broker = destinationLabel(row.destination) ?? (row.broker === 'toss' ? '토스' : row.broker === 'kiwoom' ? '키움 · 구분 미확인' : '—')
  const value = row.estimated_value
  const total = value != null && Number.isFinite(value) && (row.market === 'US' || row.market === 'KR')
    ? (row.market === 'KR' ? priceFormatter('KR')(value) + '원' : '$' + priceFormatter('US')(value)) : '—'
  return (
    <tr>
      <td className="card-title"><b>{row.symbol ?? '—'}</b> · {broker}</td>
      <td data-label="한국 시각">{Number.isFinite(at) ? dateFormat.format(at) : '—'}</td>
      <td data-label="구분">{row.source === 'bot' ? '자동' : '직접'} · {kind[row.kind] ?? '—'}</td>
      <td data-label="주문">{row.side === 'SELL' ? '매도' : row.side === 'BUY' ? '매수' : '—'} {row.quantity != null && row.quantity.toLocaleString() + '주'}</td>
      <td data-label="예상 금액">{total}</td>
      <td data-label="접수 상태"><b className={pending(row) ? 'warn' : row.status === 'rejected' ? 'error' : ''}>{labels[row.status] ?? '확인 필요'}</b></td>
      <td data-label="증권사 번호">{row.broker_order_id || '—'}</td>
    </tr>
  )
}

export default function SubmissionHistory({ revision }: { revision: number }) {
  const [open, setOpen] = useState(false)
  const [filter, setFilter] = useState(false)
  const load = useCallback(async (signal: AbortSignal) => {
    const result = await tradingApi.submissions(signal)
    if (!Array.isArray(result?.items) || result.items.some(r => !r || typeof r.status !== 'string')) {
      throw new Error('주문 전송 기록을 확인할 수 없습니다.')
    }
    return result.items
  }, [])
  const { data, error, reload, loading } = useMarketResource('submissions', load)
  const unresolved = data?.filter(pending) ?? []
  const rows = (filter ? unresolved : data) ?? []
  useEffect(() => { if (revision > 0) reload() }, [revision, reload])
  useEffect(() => {
    if (!data?.some(r => r.status === 'pending')) return
    const timer = window.setInterval(() => { if (!document.hidden) reload() }, 15000)
    return () => window.clearInterval(timer)
  }, [data, reload])
  useEffect(() => { if (data && !unresolved.length) setFilter(false) }, [data, unresolved.length])
  return (
    <section className="receipt-box" id="submissions">
      <div className="account-head">
        <button type="button" className="link" aria-expanded={open} onClick={() => setOpen(!open)}>
          {open ? '▾' : '▸'} 주문 전송 기록 {data && `(${data.length})`}
        </button>
        <span className="small muted">이 계정에서 보낸 최근 100건 · 한국 시각</span>
        <div className="spacer" />
        <button type="button" className="link" disabled={loading} onClick={reload}>{loading ? '확인 중…' : '기록 갱신'}</button>
      </div>
      {error && <p role="alert" className="error small">{error}{data && ' 이전 기록이 표시됩니다.'}</p>}
      {unresolved.length > 0 && <p className="warn small" role="status">
        아직 접수 결과가 확인되지 않은 주문이 {unresolved.length}건 있습니다. 다시 보내기 전에 증권사 주문 내역을 확인하세요.{' '}
        <button type="button" className="link" onClick={() => { setOpen(true); setFilter(!filter || !open) }}>
          {filter && open ? '전체 보기' : '해당 주문 보기'}
        </button>
      </p>}
      {open && <>
        <p className="small muted">접수는 증권사가 주문을 받은 단계입니다. 실제로 거래된 수량과 가격은 아래 주문 내역에서 확인하세요. 전송 중이거나 결과가 불분명한 주문은 일일 한도에 포함됩니다.</p>
        <div className="trades-wrap">
          <table className="trades left-first cards">
            <thead><tr><th>종목·증권사</th><th>한국 시각</th><th>구분</th><th>주문</th><th>예상 금액</th><th>접수 상태</th><th>증권사 번호</th></tr></thead>
            <tbody>
              {rows.map((row, i) => <Receipt key={i} row={row} />)}
              {data && !rows.length && <tr><td colSpan={7} className="muted">전송 기록이 없습니다.</td></tr>}
            </tbody>
          </table>
        </div>
      </>}
    </section>
  )
}
