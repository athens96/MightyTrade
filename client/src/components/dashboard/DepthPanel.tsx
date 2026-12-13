import { useState } from 'react'
import type { BookLevel } from '../../api/market'
import type { Side } from '../../api/trading'
import type { Market } from '../../api/types'
import type { RealtimeData } from '../../hooks/useRealtime'
import { bookDelay, simulateFill, summarizeBook, type VisibleBook } from '../../lib/depth'
import { formatTickTime } from '../../lib/marketRefresh'
import { tradeMillis } from '../../lib/marketStream'
import { priceFormatter } from '../chart/format'
import './depth.css'

const units = (n: number) => n.toLocaleString('ko-KR')
function money(n: number, market: Market) {
  return market === 'KR'
    ? `${n.toLocaleString('ko-KR', { maximumFractionDigits: 2 })}원`
    : `$${n.toLocaleString('en-US', { minimumFractionDigits: 2, maximumFractionDigits: 4 })}`
}

function FillEstimate({ depth, market }: { depth: VisibleBook; market: Market }) {
  const [side, setSide] = useState<Side>('BUY')
  const [size, setSize] = useState('100')
  const qty = /^\d+$/.test(size) ? Number(size) : 0
  const valid = Number.isSafeInteger(qty) && qty > 0
  const result = simulateFill(depth, side, qty)
  return (
    <details className="ob-simulator">
      <summary>수량별 체결 가격 계산</summary>
      <div className="ob-inputs">
        <div role="group" aria-label="모의 계산 방향">
          <button type="button" aria-pressed={side === 'BUY'} onClick={() => setSide('BUY')}>매수</button>
          <button type="button" aria-pressed={side === 'SELL'} onClick={() => setSide('SELL')}>매도</button>
        </div>
        <label>수량 <input aria-label="모의 계산 수량" inputMode="numeric" value={size}
          maxLength={16} onChange={e => setSize(e.target.value)} /> 주</label>
      </div>
      {result ? <>
        <dl>
          <dt>체결 가능 수량</dt><dd>{units(result.filled)}주</dd>
          <dt>평균 가격</dt><dd>{money(result.average, market)}</dd>
          <dt>마지막 체결 가격</dt><dd>{money(result.worst, market)}</dd>
          <dt>예상 {side === 'BUY' ? '지출' : '수령액'}</dt><dd>{money(result.amount, market)}</dd>
          <dt title="가장 유리한 호가에 체결 가능 수량을 전부 거래했을 때와의 차이입니다.">첫 호가보다 {side === 'BUY' ? '더 내는 돈' : '덜 받는 돈'}</dt>
          <dd>{money(result.cost, market)}</dd>
        </dl>
        {result.unfilled > 0 && <p className="warn-text">나머지 {units(result.unfilled)}주는 표시된 잔량이 부족해 계산에서 뺐습니다.</p>}
      </> : <p className="warn-text">{!valid ? '수량은 1주 이상의 정수로 입력하세요.' :
        !(side === 'BUY' ? depth.asks : depth.bids).length ? '반대편 호가에 잔량이 없습니다.' : '금액이 너무 커서 계산할 수 없습니다.'}</p>}
      <p className="muted">주문을 보내지 않습니다. 표시된 잔량이 그대로라고 가정하며 수수료와 세금을 제외합니다. 실제 체결은 달라질 수 있습니다.</p>
    </details>
  )
}

interface Props {
  live: RealtimeData
  market: Market
  prevClose: number | null
  now: number
  simulation: boolean
  compact: boolean
  onPick: (price: number) => void
}

export default function DepthPanel({ live, market, prevClose, now, simulation, compact, onPick }: Props) {
  const { book, bookSource, lastOrderbookAt, bookError, refreshing, refresh } = live
  const depth = book && summarizeBook(book, compact ? 5 : 10)
  const delayed = !!book && !simulation && bookDelay(now, lastOrderbookAt, book.timestamp)
  const disabled = delayed || bookError || simulation || !depth || depth.crossed
  const time = tradeMillis(book?.timestamp)
  const source = bookSource === 'kiwoom' ? '키움증권' : bookSource === 'toss' ? '토스증권' : '증권사'
  const fmt = priceFormatter(market)
  const max = depth ? Math.max(1, ...depth.asks.map(l => l.volume), ...depth.bids.map(l => l.volume)) : 1

  const row = (l: BookLevel, side: 'ask' | 'bid') => {
    const r = prevClose && prevClose > 0 ? (l.price / prevClose - 1) * 100 : null
    const descr = `${side === 'ask' ? '매도' : '매수'} 호가 ${money(l.price, market)} · ${units(l.volume)}주`
    const volume = <><i style={{ width: `${l.volume / max * 100}%` }} />{units(l.volume)}</>
    return <button type="button" key={`${side}${l.price}`} className={`ob-row ${side}`}
      disabled={disabled} aria-label={disabled ? descr : `${descr} · 주문 가격에 입력`}
      onClick={() => { if (!disabled && !bookDelay(Date.now(), lastOrderbookAt, book?.timestamp)) onPick(l.price) }}
      title={disabled ? descr : `${descr} · 누르면 주문 가격에 입력합니다`}>
      <span className="ob-vol">{side === 'ask' && volume}</span>
      <span className={`ob-price ${r === null ? '' : r > 0 ? 'up' : r < 0 ? 'down' : ''}`}>
        {fmt(l.price)}
        {r !== null && <small>{r > 0 ? '+' : ''}{r.toFixed(2)}%</small>}
      </span>
      <span className="ob-vol right">{side === 'bid' && volume}</span>
    </button>
  }

  return <section className="orderbook" aria-label="매도·매수 호가와 잔량">
    <div className="ob-heading">
      <span className={simulation || delayed ? 'warn-text' : 'muted'}>
        {simulation ? '모의 호가 · 계산 전용' : !book ? '호가 조회' :
          <>{source} · {time != null ? `기준 ${formatTickTime(book.timestamp)}` :
            `수신 ${lastOrderbookAt ? new Date(lastOrderbookAt).toLocaleTimeString('en-GB') : '-'}`}</>}
      </span>
      <button type="button" disabled={refreshing} onClick={refresh}>{refreshing ? '조회 중…' : '새 호가 조회'}</button>
    </div>
    {bookError && <p className="warn-text" role="status">호가를 확인하지 못했습니다. 증권사 연결과 종목을 확인해 주세요.</p>}
    {delayed && <p className="warn-text" role="status">호가 시각이 현재와 30초 넘게 차이 납니다. 새로 조회한 뒤 가격을 확인하세요.</p>}
    {!depth && !refreshing && !bookError && <p className="muted">표시할 수 있는 호가 잔량이 없습니다.</p>}
    {depth && <>
      {depth.crossed ? <p className="warn-text" role="status">매수 호가가 매도 호가보다 높아 계산과 가격 입력을 멈췄습니다.</p> :
        <div className="ob-gap" title="가장 낮은 매도 가격과 가장 높은 매수 가격의 차이입니다. 비율은 매수 가격 기준입니다.">
          <span>호가 차이</span><b>{depth.spread != null && depth.spreadPct != null ?
            `${money(depth.spread, market)} · ${depth.spreadPct.toFixed(3)}%` : '한쪽 잔량 없음'}</b>
        </div>}
      <div className="ob-total"><span className="down">매도 {units(depth.askSize)}주</span><span className="up">매수 {units(depth.bidSize)}주</span></div>
      <div className="ob-ratio" title="표시된 잔량에서 매도는 파랑, 매수는 빨강입니다.">
        <i style={{ width: `${depth.bidPct}%` }} />
      </div>
      {!compact && <div className="ob-note muted">표시된 잔량 중 매수 {depth.bidPct.toFixed(1)}% · 양쪽 최대 10단계</div>}
      {!compact && !depth.crossed && <FillEstimate depth={depth} market={market} />}
      {[...depth.asks].reverse().map(l => row(l, 'ask'))}
      <div className="ob-spread" />
      {depth.bids.map(l => row(l, 'bid'))}
    </>}
  </section>
}
