import { useEffect, useRef, useState } from 'react'
import { marketApi, type FlowRecord, type OrderBook, type StockResearch, type Tick } from '../../api/market'
import type { Market } from '../../api/types'
import type { StreamState } from '../../hooks/useRealtime'
import { formatTickTime } from '../../lib/marketRefresh'
import { earningsDdayBadge, formatRatio, formatSignedPct, macroTone, safeHttpUrl } from '../../lib/researchHub'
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
  const [rows, setRows] = useState<FlowRecord[] | null>(null)
  const [error, setError] = useState('')
  useEffect(() => {
    setRows(null)
    setError('')
    marketApi.investorFlow(symbol, 20).then((r) => setRows(r.records)).catch((e) => setError(e.message))
  }, [symbol])
  if (error) return <p className="muted small">{error}</p>
  if (!rows) return <p className="muted small">불러오는 중…</p>
  const v = (n: number | null) => (n === null ? '-' : `${n > 0 ? '+' : ''}${compact(n)}`)
  const c = (n: number | null) => (!n ? '' : n > 0 ? 'up' : 'down')
  const sum = (k: 'individual' | 'foreigner' | 'institution', days: number) => rows.slice(0, days).reduce((a, r) => a + (r[k] ?? 0), 0)
  return (
    <>
      <p className="muted small">순매수 수량 (주). 빨강 = 순매수, 파랑 = 순매도</p>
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

function Research({ market, symbol }: { market: Market; symbol: string }) {
  const [data, setData] = useState<StockResearch | null>(null)
  const [error, setError] = useState('')
  const [loading, setLoading] = useState(true)
  const [reloadKey, setReloadKey] = useState(0)
  const prevKey = useRef(`${market}:${symbol}`)

  useEffect(() => {
    let alive = true
    const curKey = `${market}:${symbol}`
    if (prevKey.current !== curKey) {
      prevKey.current = curKey
      setData(null)
    }
    setLoading(true)
    setError('')
    marketApi
      .research(market, symbol)
      .then((r) => {
        if (!alive) return
        setData(r)
        setLoading(false)
      })
      .catch((e) => {
        if (!alive) return
        setError((e as Error).message || '리서치 데이터를 불러오지 못했습니다.')
        setLoading(false)
      })
    return () => {
      alive = false
    }
  }, [market, symbol, reloadKey])

  if (error && !data) {
    return (
      <div className="research-card">
        <p className="error small" style={{ margin: '0 0 8px' }}>{error}</p>
        <button type="button" className="small" onClick={() => setReloadKey((k) => k + 1)}>
          ↻ 다시 시도
        </button>
      </div>
    )
  }
  if (!data) return <p className="muted small">리서치 데이터 불러오는 중…</p>

  const e = data.earnings
  const edBadge = earningsDdayBadge(e.days_until_earnings, e.next_earnings_date)
  return (
    <div className="research-hub">
      <div className="account-head" style={{ justifyContent: 'space-between', marginBottom: 4 }}>
        <span className="muted small">
          {error ? `⚠️ 갱신 실패 (${error})` : loading ? '최신 데이터 갱신 중…' : '종목·거시 통합 리서치'}
        </span>
        <button
          type="button"
          className="small"
          disabled={loading}
          title="거시 지표, 실적 일정, 최신 뉴스를 다시 불러옵니다"
          onClick={() => setReloadKey((k) => k + 1)}
        >
          {loading ? '갱신 중…' : '↻ 새로고침'}
        </button>
      </div>
      <div className="research-card" title={data.macro.summary}>
        <div className="research-card-head">
          <span className="small"><b>🌡️ 거시 시장 온도</b></span>
          <span className={`risk-audit-badge ${macroTone(data.macro.temperature)}`}>{data.macro.temperature_label}</span>
        </div>
        <div className="research-macro-grid">
          {data.macro.indicators.map((ind) => (
            <div key={ind.id} className="research-kv" title={ind.help}>
              <span className="muted small">{ind.name}</span>
              <b>
                {ind.value !== null ? `${ind.value.toLocaleString()}${ind.unit}` : '-'}{' '}
                {ind.change_pct !== null && (
                  <small className={ind.change_pct > 0 ? 'up' : ind.change_pct < 0 ? 'down' : 'muted'}>
                    {ind.change_pct > 0 ? '+' : ''}{ind.change_pct.toFixed(1)}%
                  </small>
                )}
              </b>
            </div>
          ))}
        </div>
      </div>

      <div className="research-card">
        <div className="research-card-head">
          <span className="small"><b>📅 실적 · 배당 · 핵심 재무</b></span>
          <span className={`research-badge ${edBadge.tone}`} title={edBadge.help}>{edBadge.text}</span>
        </div>
        <div className="research-macro-grid">
          <div className="research-kv" title="배당을 받기 위해 주식을 들고 있어야 하는 기준 직전일입니다">
            <span className="muted small">배당락일</span>
            <b>{e.ex_dividend_date ?? '-'}</b>
          </div>
          <div className="research-kv" title="최근 매출 성장률(전년 동기 대비)">
            <span className="muted small">매출 성장률</span>
            <b className={(e.revenue_growth_pct ?? 0) > 0 ? 'up' : (e.revenue_growth_pct ?? 0) < 0 ? 'down' : ''}>
              {formatSignedPct(e.revenue_growth_pct)}
            </b>
          </div>
          <div className="research-kv" title="주당순이익(EPS) 성장률(전년 동기 대비)">
            <span className="muted small">EPS 성장률</span>
            <b className={(e.eps_growth_pct ?? 0) > 0 ? 'up' : (e.eps_growth_pct ?? 0) < 0 ? 'down' : ''}>
              {formatSignedPct(e.eps_growth_pct)}
            </b>
          </div>
          <div className="research-kv" title="주가수익비율(PER) · 낮을수록 이익 대비 저평가">
            <span className="muted small">PER / PBR</span>
            <b>{formatRatio(e.per, '배')} / {formatRatio(e.pbr, '배')}</b>
          </div>
          <div className="research-kv" title="자기자본이익률(ROE) · 자본으로 얼마나 돈을 잘 버는지">
            <span className="muted small">ROE / 배당률</span>
            <b>{formatRatio(e.roe, '%')} / {formatRatio(e.dividend_yield_pct, '%')}</b>
          </div>
          <div className="research-kv" title="로컬 SQLite 영구 캐시에 누적 저장된 일봉 데이터 수입니다 (429 API 제한 절감)">
            <span className="muted small">로컬 시계열 캐시</span>
            <b>{data.cache.cached_bars_1d.toLocaleString()}일봉</b>
          </div>
        </div>
      </div>

      <div className="research-card">
        <div className="research-card-head">
          <span className="small"><b>📰 종목 최근 뉴스</b></span>
          <span className="muted small">{data.news.length}건</span>
        </div>
        {data.news.length === 0 ? (
          <p className="muted small" style={{ margin: '4px 0 0' }}>최근 수집된 뉴스 헤드라인이 없습니다.</p>
        ) : (
          <ul className="research-news-list">
            {data.news.map((n, i) => {
              const safeHref = safeHttpUrl(n.link)
              return (
                <li key={i}>
                  {safeHref ? (
                    <a href={safeHref} target="_blank" rel="noopener noreferrer">{n.title}</a>
                  ) : (
                    <span>{n.title}</span>
                  )}
                  <small className="muted">{n.publisher}</small>
                </li>
              )
            })}
          </ul>
        )}
      </div>
    </div>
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
