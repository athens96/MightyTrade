import { useEffect, useRef, useState, type FormEvent } from 'react'
import { useLocation } from 'react-router-dom'
import type { WatchItem } from '../../api/types'
import { useMarketData } from '../../context/MarketDataContext'
import { usePriceAlerts } from '../../context/PriceAlertContext'
import { alertSource, formatAlertPrice, MAX_ALERTS, readTarget, type PriceAlert } from '../../lib/priceAlerts'
import { AUTO_QUOTE_LIMIT, stockKey } from '../../lib/marketDesk'
import { sourceName } from '../../lib/researchHub'

const date = new Intl.DateTimeFormat('ko-KR', { timeZone: 'Asia/Seoul', month: '2-digit', day: '2-digit',
  hour: '2-digit', minute: '2-digit', second: '2-digit', hourCycle: 'h23' })

function status(rule: PriceAlert, feed: ReturnType<typeof useMarketData>, now: number) {
  if (rule.hit) return `${date.format(rule.hit.at)} · ${formatAlertPrice(rule.market, rule.hit.price)}`
  const reading = alertSource(rule, feed, now)
  if (reading.source && rule.source !== reading.source) return '시세 출처 변경 · 일시 중지'
  if (!reading.sample) return reading.reason
  if (rule.direction === 'up' ? reading.sample.price >= rule.target : reading.sample.price <= rule.target) {
    return rule.direction === 'up' ? '기준 아래로 내려오길 기다리는 중' : '기준 위로 올라오길 기다리는 중'
  }
  return '가격 확인 중'
}

function CreateAlert({ stock, onAdded }: { stock: WatchItem; onAdded: () => void }) {
  const feed = useMarketData()
  const { apply, ready } = usePriceAlerts()
  const [target, setTarget] = useState('')
  const [direction, setDirection] = useState<PriceAlert['direction']>('up')
  const [message, setMessage] = useState('')
  const [busy, setBusy] = useState(false)
  const { market, symbol } = stock
  const { source, reason, sample } = alertSource(stock, feed, Date.now())
  const parsed = readTarget(market, target)
  const atTarget = sample && parsed != null && (direction === 'up' ? sample.price >= parsed : sample.price <= parsed)
  const add = async (event: FormEvent) => {
    event.preventDefault()
    if (!ready || busy || !source || parsed == null) return
    setBusy(true)
    try {
      const id = Array.from(crypto.getRandomValues(new Uint8Array(16)), b => b.toString(16).padStart(2, '0')).join('')
      const error = await apply({ kind: 'add', rule: {
        id, market, symbol, direction, target: parsed, source, createdAt: Date.now(), hit: null,
      } })
      if (error) return setMessage(error)
      setMessage(`${symbol} ${formatAlertPrice(market, parsed)} ${direction === 'up' ? '이상' : '이하'} 알림을 등록했습니다.`)
      setTarget('')
      onAdded()
    } catch {
      setMessage('가격 알림을 등록하지 못했습니다.')
    } finally {
      setBusy(false)
    }
  }
  return (
    <form onSubmit={add}>
      <div className="alert-create">
        <div className="desk-segments" role="group" aria-label="가격 통과 방향">
          <button type="button" disabled={busy} aria-pressed={direction === 'up'}
            onClick={() => { setDirection('up'); setMessage('') }}>↑ 오를 때</button>
          <button type="button" disabled={busy} aria-pressed={direction === 'down'}
            onClick={() => { setDirection('down'); setMessage('') }}>↓ 내릴 때</button>
        </div>
        <label className="size-input">
          <input aria-label="알림 기준 가격" value={target} maxLength={30} disabled={busy} inputMode={market === 'KR' ? 'numeric' : 'decimal'}
            onChange={e => { setTarget(e.target.value); setMessage('') }} placeholder="기준 가격" autoComplete="off" />
          <small>{market === 'KR' ? '원' : '달러'}</small>
        </label>
        <button type="submit" className="desk-primary" disabled={!ready || !source || parsed == null || busy}>
          {busy ? '등록 중…' : '알림 등록'}
        </button>
        {source && <small>{sourceName(source)}</small>}
      </div>
      {reason && <p className="desk-warning">{reason}{source ? ' · 등록 후 시세가 갱신되면 확인을 시작합니다.' : ' · 관심 목록과 시세를 확인하세요.'}</p>}
      {target && parsed == null && <p className="desk-warning">0보다 큰 가격을 {market === 'KR' ? '1원 단위' : '소수점 넷째 자리 이내'}로 입력하세요.</p>}
      {atTarget && <p className="desk-warning">이미 조건에 도달했습니다. 가격이 기준 {direction === 'up' ? '아래로 내려갔다가 다시 오를' : '위로 올랐다가 다시 내릴'} 때 알립니다.</p>}
      {message && <p className="desk-note" role="status">{message}</p>}
    </form>
  )
}

export default function PriceAlerts({ stock }: { stock: WatchItem | null }) {
  const { items, error, apply } = usePriceAlerts()
  const { state, key } = useLocation()
  const selectedId = typeof state?.showPriceHistory === 'string' ? state.showPriceHistory : null
  const selectedRow = useRef<HTMLDivElement>(null)
  const [view, setView] = useState<'active' | 'history' | null>(selectedId ? 'history' : null)
  useEffect(() => {
    if (selectedId) setView('history')
  }, [key, selectedId])
  useEffect(() => {
    if (view === 'history' && selectedId) selectedRow.current?.scrollIntoView({ block: 'nearest' })
  }, [key, view, selectedId, items.length])
  const [message, setMessage] = useState('')
  const feed = useMarketData()
  const active = items.filter(r => !r.hit)
  const history = items.filter(r => r.hit)
  const rows = view === 'history' ? history : active
  const now = Date.now()
  const go = (r: PriceAlert) => {
    const item = feed.watchlist.find(w => w.market === r.market && w.symbol === r.symbol)
    feed.setActiveMarket(r.market)
    feed.setSelectedForMarket(r.market, item ?? { market: r.market, symbol: r.symbol, name: r.symbol })
  }
  const remove = async (r: PriceAlert) => {
    const result = await apply({ kind: 'remove', id: r.id })
    setMessage(result || `${r.symbol} ${r.hit ? '기록을 지웠습니다.' : '알림을 해제했습니다.'}`)
  }
  return (
    <section className="desk-card price-alerts">
      <header className="desk-card-head">
        <h3>가격 알림 {stock && <small>{stock.symbol} · 한 번만</small>}</h3>
        <button type="button" aria-expanded={view === 'active'} onClick={() => setView(view === 'active' ? null : 'active')}>등록 {active.length}</button>
        <button type="button" aria-expanded={view === 'history'} onClick={() => setView(view === 'history' ? null : 'history')}>도달 기록 {history.length}</button>
      </header>
      {error && <p role="alert" className="desk-warning">{error} <button type="button" onClick={() => void apply({ kind: 'read' })}>다시 확인</button></p>}
      {stock ? <CreateAlert key={stockKey(stock)} stock={stock} onAdded={() => { setMessage(''); setView('active') }} />
        : <p className="desk-note">종목 검색에서 관심종목을 선택해 알림을 등록하세요.</p>}
      {view && <div className="alert-list">
        {!rows.length && <p className="desk-note">{view === 'history' ? '도달한 가격이 없습니다.' : '등록된 알림이 없습니다.'}</p>}
        {rows.map(r => <div key={r.id} ref={r.id === selectedId ? selectedRow : undefined} className={r.id === selectedId ? 'selected-alert' : ''}>
          <button type="button" className="alert-symbol" onClick={() => go(r)}>{r.symbol}</button>
          <div><b>{formatAlertPrice(r.market, r.target)} {r.direction === 'up' ? '이상' : '이하'}</b>
            <small>{sourceName(r.source)} · {status(r, feed, now)}</small>
          </div>
          <button type="button" onClick={() => void remove(r)}
            aria-label={`${r.symbol} ${r.target} ${r.hit ? '기록 지우기' : '알림 해제'}`}>{r.hit ? '지우기' : '해제'}</button>
        </div>)}
        {message && <p role="status" className="desk-note">{message}</p>}
      </div>}
      <p className="desk-note">이 브라우저에서 앱을 보고 있을 때만 확인합니다. 시세 조회 사이에 지나간 가격은 놓칠 수 있습니다.</p>
      <details className="desk-help">
        <summary>알림이 울리는 조건과 저장 범위</summary>
        <p>직전 가격이 기준 아래에서 기준 이상으로 오르거나, 기준 위에서 기준 이하로 내려갈 때 한 번 알립니다. 꺼진 화면에서 돌아오거나 시세가 끊기면 다시 조회한 첫 가격부터 비교합니다.</p>
        <p>시장별 관심 목록 앞 {AUTO_QUOTE_LIMIT}개에서 같은 출처의 최근 5분 시세를 비교합니다. 목록 자동 갱신을 끄면 중지됩니다. 다른 화면이나 시장에서는 확인 간격이 길어질 수 있습니다.</p>
        <p>계정별로 알림 {MAX_ALERTS}개와 최근 도달 기록 60개를 이 브라우저에 보관합니다. 시각은 한국 기준입니다. 사이트 데이터를 지우면 사라집니다. 서버 알림이나 자동 주문은 실행하지 않습니다.</p>
      </details>
    </section>
  )
}
