import { useCallback, useEffect, useState } from 'react'
import { marketApi, type OrderBook, type Tick } from '../../api/market'
import type { Market } from '../../api/types'
import type { StreamState } from '../../hooks/useRealtime'
import { formatTickTime } from '../../lib/marketRefresh'
import { flowSum } from '../../lib/researchHub'
import Research from '../research/ResearchPanels'
import { useMarketResource } from '../../hooks/useMarketResource'
import { compact, priceFormatter } from '../chart/format'
import CommitteePanel from '../ai/CommitteePanel'
import OrderTicket from '../trading/OrderTicket'

const STATE_LABEL: Record<StreamState, string> = {
  connecting: '연결 중', connected: '실시간', reconnecting: '재연결 중', unavailable: '실시간 미제공',
}

function Book({ book, prevClose, market, onPick, levels = 10 }: { book: OrderBook; prevClose: number | null; market: Market; onPick: (p: number) => void; levels?: number }) {
  const fmt = priceFormatter(market)
  const asks = [...book.asks.slice(0, levels)].reverse() // highest ask on top, best ask just above the spread
  const bids = book.bids.slice(0, levels)
  const max = Math.max(1, ...asks.map((l) => l.volume), ...bids.map((l) => l.volume))
  const rel = (p: number) => (prevClose ? ((p / prevClose - 1) * 100) : null)
  const row = (l: { price: number; volume: number }, side: 'ask' | 'bid', i: number) => {
    const r = rel(l.price)
    return (
      <div key={`${side}${i}`} className={`ob-row ${side}`} onClick={() => onPick(l.price)} title="클릭하면 주문 가격으로 입력">
        <span className="ob-vol">
          {side === 'ask' && <i style={{ width: `${(l.volume / max) * 100}%` }} />}
          {side === 'ask' ? l.volume.toLocaleString() : ''}
        </span>
        <span className={`ob-price ${r === null ? '' : r > 0 ? 'up' : r < 0 ? 'down' : ''}`}>
          {fmt(l.price)}
          {r !== null && <small>{r > 0 ? '+' : ''}{r.toFixed(2)}%</small>}
        </span>
        <span className="ob-vol right">
          {side === 'bid' && <i style={{ width: `${(l.volume / max) * 100}%` }} />}
          {side === 'bid' ? l.volume.toLocaleString() : ''}
        </span>
      </div>
    )
  }
  const askTotal = book.asks.reduce((a, l) => a + l.volume, 0)
  const bidTotal = book.bids.reduce((a, l) => a + l.volume, 0)
  return (
    <div className="orderbook">
      {asks.map((l, i) => row(l, 'ask', i))}
      <div className="ob-spread" />
      {bids.map((l, i) => row(l, 'bid', i))}
      <div className="ob-total small">
        <span className="down">매도 잔량 {compact(askTotal)}</span>
        <span className="up">매수 잔량 {compact(bidTotal)}</span>
      </div>
    </div>
  )
}

function Ticks({ ticks, market }: { ticks: Tick[]; market: Market }) {
  const fmt = priceFormatter(market)
  return (
    <table className="ticks">
      <thead>
        <tr><th>시각</th><th>체결가</th><th>수량</th></tr>
      </thead>
      <tbody>
        {ticks.slice(0, 30).map((t, i) => {
          const prev = ticks[i + 1]?.price
          const c = prev === undefined || t.price === prev ? '' : t.price > prev ? 'up' : 'down'
          return (
            <tr key={`${t.timestamp}-${i}`}>
              <td className="muted">{formatTickTime(t.timestamp)}</td>
              <td className={c}>{fmt(t.price)}</td>
              <td>{t.volume.toLocaleString()}</td>
            </tr>
          )
        })}
      </tbody>
    </table>
  )
}

function Flow({ symbol }: { symbol: string }) {
  const load = useCallback((signal: AbortSignal) =>
    marketApi.investorFlow(symbol, 20, signal).then(r => r.records), [symbol])
  const { data: rows, error } = useMarketResource(symbol, load)
  if (error) return <p className="muted small">{error}</p>
  if (!rows) return <p className="muted small">불러오는 중…</p>
  const v = (n: number | null) => (n === null ? '-' : `${n > 0 ? '+' : ''}${compact(n)}`)
  const c = (n: number | null) => (!n ? '' : n > 0 ? 'up' : 'down')
  const sum = (k: 'individual' | 'foreigner' | 'institution', days: number) => flowSum(rows, k, days)
  return (
    <>
      <p className="muted small">순매수 수량(주) · 빨강은 순매수, 파랑은 순매도입니다. 일부 날짜의 자료가 없으면 합계를 비워 둡니다.</p>
      <table className="ticks flow">
        <thead>
          <tr><th>날짜</th><th>개인</th><th>외국인</th><th>기관</th></tr>
        </thead>
        <tbody>
          {[5, 20].map((d) => (
            <tr key={d} className="flow-sum">
              <td>{d}일 합계</td>
              {(['individual', 'foreigner', 'institution'] as const).map((k) => <td key={k} className={c(sum(k, d))}>{v(sum(k, d))}</td>)}
            </tr>
          ))}
          {rows.map((r) => (
            <tr key={r.date}>
              <td className="muted">{r.date.slice(5)}</td>
              <td className={c(r.individual)}>{v(r.individual)}</td>
              <td className={c(r.foreigner)}>{v(r.foreigner)}</td>
              <td className={c(r.institution)}>{v(r.institution)}</td>
            </tr>
          ))}
        </tbody>
      </table>
      {rows[0]?.foreign_holding_pct != null && (
        <p className="small">외국인 보유율 <b>{rows[0].foreign_holding_pct.toFixed(2)}%</b></p>
      )}
    </>
  )
}

interface Props {
  market: Market
  symbol: string
  name?: string
  lastPrice: number | null
  book: OrderBook | null
  ticks: Tick[]
  state: StreamState
  prevClose: number | null
}

/** Right column: live orderbook + ticks, and investor flows (KR). */
export default function SidePanel({ market, symbol, name, lastPrice, book, ticks, state, prevClose }: Props) {
  const [tab, setTab] = useState<'book' | 'order' | 'flow' | 'research' | 'committee'>('book')
  const [picked, setPicked] = useState<number | null>(null)
  useEffect(() => setPicked(null), [symbol])
  const pick = (p: number) => {
    setPicked(p)
    setTab('order')
  }
  return (
    <aside className="side-panel">
      <div className="tabs">
        <button className={tab === 'book' ? 'active' : ''} title="실시간 매수·매도 대기 물량(호가창)과 방금 체결된 내역을 봅니다" onClick={() => setTab('book')}>호가·체결</button>
        <button className={tab === 'order' ? 'active' : ''} title="호가창을 보면서 안전하게 매수·매도 주문을 넣습니다" onClick={() => setTab('order')}>주문</button>
        <button className={tab === 'flow' ? 'active' : ''} title="최근 20일간 개인·외국인·기관이 얼마나 사고팔았는지 확인합니다 (국내 종목 전용)" onClick={() => setTab('flow')}>수급</button>
        <button className={tab === 'research' ? 'active' : ''} title="거시 시장 온도(VIX·환율·금리), 실적발표일, 재무 성장률, 종목 최신 뉴스를 한곳에서 봅니다" onClick={() => setTab('research')}>리서치</button>
        <button className={tab === 'committee' ? 'active' : ''} title="기술적·재무·뉴스/거시·리스크 4인 분석가와 강세/약세 찬반 토론으로 1클릭 종목 진단을 받습니다" onClick={() => setTab('committee')}>🏛️ AI 위원회</button>
        <div className="spacer" />
        {tab === 'book' && <span className={`stream-state ${state}`}><i className="dot" aria-hidden />{STATE_LABEL[state]}</span>}
      </div>
      {tab === 'book' && (
        <>
          {book ? <Book book={book} prevClose={prevClose} market={market} onPick={pick} /> : <p className="muted small">{state === 'unavailable' ? '토스증권 연동 시 제공됩니다' : '불러오는 중…'}</p>}
          {ticks.length > 0 && <Ticks ticks={ticks} market={market} />}
        </>
      )}
      {tab === 'order' && (
        <>
          {book && <Book book={book} prevClose={prevClose} market={market} onPick={pick} levels={5} />}
          <OrderTicket market={market} symbol={symbol} name={name} lastPrice={lastPrice} pickedPrice={picked} />
        </>
      )}
      {tab === 'flow' && (market === 'KR' ? <Flow symbol={symbol} /> : <p className="muted small">투자자별 수급은 국내 종목만 제공됩니다.</p>)}
      {tab === 'research' && <Research market={market} symbol={symbol} />}
      {tab === 'committee' && <CommitteePanel market={market} symbol={symbol} compact />}
    </aside>
  )
}
