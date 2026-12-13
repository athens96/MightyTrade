import { useId, useLayoutEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import type { Market } from '../../api/types'
import { useDailyBars } from '../../hooks/useDailyBars'
import { direction, quoteTime, signed } from '../../lib/marketDesk'
import { eventPrices, sameEnvironment } from '../../lib/marketEvents'
import { sourceName } from '../../lib/researchHub'
import { priceFormatter } from '../chart/format'
import TrendChart from './TrendChart'
import './events.css'

interface EventInfo {
  market: Market
  symbol: string
  day: string
  title: string
  source: string
  kind: '기사' | '공시'
}

function EventDialog({ event, dismiss }: { event: EventInfo; dismiss: () => void }) {
  const { market, symbol, day, title, kind, source } = event
  const id = useId()
  const dialog = useRef<HTMLDialogElement>(null)
  const { data, loading, error, reload } = useDailyBars(market, [symbol])
  const reading = data?.[0]
  const saved = reading?.data
  const compatible = saved && sameEnvironment(source, saved.provider)
  const view = compatible ? eventPrices(symbol, saved.candles, day) : null
  const format = priceFormatter(market)
  const labels = ['직전 일봉', '기준 일봉', '다음 일봉', '일봉 5개 뒤']
  useLayoutEffect(() => {
    const element = dialog.current
    if (!element) return
    element.showModal()
    return () => element.close()
  }, [])

  return createPortal(
    <dialog ref={dialog} aria-labelledby={id} className="market-desk event-dialog"
      onCancel={e => { e.preventDefault(); dismiss() }}>
      <header className="desk-card-head">
        <h3 id={id}>{symbol} · {kind} 전후 주가</h3>
        <button type="button" disabled={loading} onClick={reload}>{loading ? '조회 중…' : '일봉 다시 조회'}</button>
        <button type="button" onClick={dismiss}>닫기</button>
      </header>
      <p className="event-title">{title}</p>
      <p className="desk-note">{sourceName(source)} · {kind === '기사' ? '보도일' : '접수일'} {day} ({market === 'KR' ? '한국' : '미국 동부'} 날짜)</p>
      {(error || reading?.error) && <p className="desk-warning" role="alert">일봉을 새로 확인하지 못했습니다. {saved && '이전에 조회한 값입니다.'}</p>}
      {loading && !saved && <p className="desk-note" role="status">전후 거래일의 종가를 확인하고 있습니다.</p>}
      {saved && !compatible && <p className="desk-warning">자료와 시세의 출처가 다르거나 모의 자료가 섞여 비교할 수 없습니다.</p>}
      {compatible && !view && <p className="desk-warning">기준일 전후의 종가가 모두 필요합니다. 자료가 부족해 비교할 수 없습니다.</p>}
      {saved && view && <>
        <div className="event-legend">
          <strong>기준 일봉 {view.day}</strong>
          <span>{sourceName(saved.provider)} · {quoteTime(saved.updatedAt)} 조회 (한국)</span>
        </div>
        {day !== view.day && <p className="desk-warning">해당 날짜의 일봉이 없어 이후 처음 확인되는 일봉을 표시합니다.</p>}
        <div className="event-points">
          {view.points.map((point, i) => <div key={point.offset}>
            <small>{labels[i]}</small>
            <time>{point.day ?? '자료 없음'}</time>
            <b>{point.price != null ? format(point.price) + (market === 'KR' ? '원' : '달러') : '—'}</b>
            <span className={direction(point.change)}>{i === 0 ? '비교 기준' : signed(point.change)}</span>
          </div>)}
        </div>
        <TrendChart key={view.day} result={view.result} market={market} mode="prices" marker={view.index} />
        <p className="desk-note">주황선은 기준 일봉입니다. 모든 등락률은 그 직전 일봉의 종가와 비교합니다. 일봉은 조회된 순서로 세며 장중 가격은 달라질 수 있습니다.</p>
        <p className="desk-note">장 마감 뒤에 알려진 내용은 당일 종가에 반영되지 않았을 수 있습니다. 이 비교만으로 가격이 바뀐 이유를 알 수는 없습니다.</p>
      </>}
    </dialog>, document.body,
  )
}

export default function EventPrices({ label = '전후 주가', ...event }: EventInfo & { label?: string }) {
  const [open, setOpen] = useState(false)
  return <>
    <button type="button" className="event-trigger" aria-haspopup="dialog"
      title={`${event.symbol} · 현지 ${event.day} 전후의 종가를 확인합니다.`} onClick={() => setOpen(true)}>{label}</button>
    {open && <EventDialog event={event} dismiss={() => setOpen(false)} />}
  </>
}
