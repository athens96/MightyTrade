import { useState } from 'react'
import { Link } from 'react-router-dom'
import type { Market, WatchItem } from '../../api/types'
import type { PositionsSnapshot } from '../../lib/accountSummary'
import { outcomeOf, positionTotals, selectPositions, type LivePosition, type PositionFilters } from '../../lib/livePositions'
import { validSymbol } from '../../lib/marketDesk'
import { priceFormatter } from '../chart/format'
import './positions.css'

interface PositionsProps {
  rows: LivePosition[]
  snapshot: PositionsSnapshot | null
  loading: boolean
  error: string
  onReload: () => void
  onChart: (item: WatchItem) => void
  pollSeconds: number
}

const krw = priceFormatter('KR')
const usd = priceFormatter('US')
const unitPrices = {
  KR: new Intl.NumberFormat('ko-KR', { maximumFractionDigits: 2 }),
  US: new Intl.NumberFormat('en-US', { minimumFractionDigits: 2, maximumFractionDigits: 4 }),
}
const smallRate = new Intl.NumberFormat('ko-KR', { maximumFractionDigits: 6 })
const labels = { KR: '국내', US: '미국' }
const outcomes = [
  ['gain', '수익'], ['loss', '손실'], ['flat', '보합'], ['unknown', '미확인'],
] as const
const time = new Intl.DateTimeFormat('ko-KR', {
  timeZone: 'Asia/Seoul', month: 'numeric', day: 'numeric', hour: '2-digit', minute: '2-digit', second: '2-digit', hourCycle: 'h23',
})

const qty = (n: number) => n.toLocaleString('ko-KR', { maximumFractionDigits: 10 }) + '주'
const sign = (n: number) => n > 0 ? '+' : n < 0 ? '−' : ''
const tone = (n: number | null) => n == null ? 'is-missing' : n > 0 ? 'is-gain' : n < 0 ? 'is-loss' : ''
function unitPrice(value: number | null, market: Market | null) {
  if (value == null || market == null) return '—'
  const price = unitPrices[market].format(value)
  return market === 'KR' ? price + '원' : '$' + price
}
function money(value: number | null, market: Market | null, signed = false) {
  if (value == null || market == null) return '—'
  const n = Math.abs(value)
  const text = market === 'KR' ? krw(n) + '원' : '$' + usd(n)
  return (signed ? sign(value) : '') + text
}
function percent(n: number | null) {
  if (n == null) return '—'
  const a = Math.abs(n)
  return sign(n) + (a > 0 && a < 0.005 ? smallRate.format(a) : a.toFixed(2)) + '%'
}

function MarketSummary({ rows, market }: { rows: LivePosition[]; market: Market }) {
  const t = positionTotals(rows, market)
  if (!t.count) return null
  return (
    <section className="pos-market" aria-label={labels[market] + ' 보유 합계'}>
      <div className="pos-market-name">
        <span>{labels[market]} 주식 <small>{t.count}종목</small></span>
        <small>{market === 'KR' ? 'KRW' : 'USD'}</small>
      </div>
      <div className="pos-market-main">
        <strong>{money(t.value, market)}</strong>
        <b className={tone(t.rate)} title="평가손익 합계를 매입금액 합계로 나눈 수익률입니다.">{percent(t.rate)}</b>
      </div>
      <div className="pos-market-pnl">평가손익 <b className={tone(t.pnl)}>{money(t.pnl, market, true)}</b></div>
      {t.priced !== t.count && <small className="pos-partial">
        {t.priced ? `가격과 평단을 확인한 ${t.priced}종목 기준` : '가격 또는 평단 확인 필요'}
      </small>}
    </section>
  )
}

function Distribution({ rows, active, choose }: {
  rows: LivePosition[]
  active: PositionFilters['outcome']
  choose: (o: PositionFilters['outcome']) => void
}) {
  const counts = outcomes.map(([key, text]) => ({ key, text, count: rows.filter(r => outcomeOf(r) === key).length }))
  return (
    <section className="pos-distribution" aria-label="계좌 전체 수익과 손실 종목 수">
      <div className="pos-market-name">계좌 전체 <b>{rows.length}종목</b></div>
      <div className="pos-track" aria-hidden="true">
        {counts.map(({ key, count }) => count > 0 && <span key={key} className={'pos-' + key} style={{ flexGrow: count }} />)}
      </div>
      <div className="pos-outcomes">
        {counts.map(({ key, text, count }) => (key !== 'unknown' || count > 0 || active === key) && <button type="button"
          className={'pos-' + key} key={key} aria-pressed={active === key} disabled={!count && active !== key}
          onClick={() => choose(active === key ? undefined : key)}
          title={`${text} 종목만 봅니다. 다시 누르면 필터가 해제됩니다.`}>
          <i aria-hidden="true" />{text} <b>{count}</b>
        </button>)}
      </div>
    </section>
  )
}

function PositionRow({ row, onChart }: { row: LivePosition; onChart: PositionsProps['onChart'] }) {
  const { market, symbol, name, bots, quantity } = row
  const stock = market && validSymbol(market, symbol) ? { market, symbol, name } : null
  const botQty = bots.reduce((total, b) => total + b.quantity, 0)
  return (
    <tr>
      <th scope="row" className="pos-stock">
        {stock ? <button type="button" onClick={() => onChart(stock)} title={name + ' 시세와 차트 열기'}>{name}</button> : <b>{name}</b>}
        <small>{market ? labels[market] : '통화 미확인'}{symbol !== name && ' · ' + symbol}</small>
      </th>
      <td className="pos-price" data-label="현재가">{unitPrice(row.price, market)}</td>
      <td className="pos-rate" data-label="수익률">
        <b className={tone(row.rate)}>{percent(row.rate)}</b>
      </td>
      <td data-label="평가손익" className={'pos-pnl ' + tone(row.pnl)}>{money(row.pnl, market, true)}</td>
      <td data-label="평균단가" className="pos-avg">{unitPrice(row.avg, market)}</td>
      <td data-label="보유 수량" className="pos-count">{qty(quantity)}</td>
      <td data-label="평가금액" className="pos-value">{money(row.value, market)}</td>
      <td data-label="봇 보유 기록" className="pos-bots">
        {bots.length === 0 ? <span className="is-missing">—</span> : <>
          {bots.map(bot => <span key={bot.id}>{bot.name}{!bot.enabled && ' (정지)'} <small>{qty(bot.quantity)}</small></span>)}
          {Math.abs(botQty - quantity) > 1e-8 && <small className="pos-partial">계좌와 수량 차이</small>}
        </>}
      </td>
    </tr>
  )
}

function Holdings({ rows, onChart }: Pick<PositionsProps, 'rows' | 'onChart'>) {
  const [filters, setFilters] = useState<PositionFilters>({})
  const change = (patch: PositionFilters) => setFilters(prev => ({ ...prev, ...patch }))
  const visible = selectPositions(rows, filters)
  const filtered = Boolean(filters.query || filters.market || filters.botsOnly || filters.outcome)
  const sort = filters.sort ?? 'highest'
  const botCount = rows.filter(r => r.bots.length > 0).length
  return <>
    <div className="pos-summary">
      <MarketSummary market="KR" rows={rows} />
      <MarketSummary market="US" rows={rows} />
      <Distribution rows={rows} active={filters.outcome} choose={outcome => change({ outcome })} />
    </div>
    <div className="pos-legend">
      <span>계좌 전체 평가금액과 수익률 · 매도 비용 차감 전</span>
      <span>수익·손실 숫자를 누르면 해당 종목만 표시됩니다.</span>
    </div>

    <section className="pos-list" aria-label="실제 보유 종목">
      <div className="pos-filters">
        <div className="pos-markets" role="group" aria-label="시장 선택">
          {([undefined, 'KR', 'US'] as const).map(m => <button key={m ?? 'all'} type="button"
            aria-pressed={filters.market === m} onClick={() => change({ market: m })}>
            {m ? labels[m] : '전체'}</button>)}
        </div>
        <button type="button" className="pos-bot-switch" aria-pressed={!!filters.botsOnly}
          title="실거래·반자동 봇의 보유 기록과 같은 종목만 봅니다. 수량과 손익은 계좌 전체 기준입니다."
          onClick={() => change({ botsOnly: !filters.botsOnly })}>봇 보유만 <b>{botCount}</b></button>
        <input type="search" aria-label="종목명, 종목 코드, 봇 이름 검색" placeholder="종목명 · 코드 · 봇 이름"
          value={filters.query ?? ''} onChange={e => change({ query: e.target.value })} />
        <select aria-label="종목 정렬" value={sort} onChange={e => change({ sort: e.target.value as PositionFilters['sort'] })}>
          <option value="highest">수익률 높은 순</option>
          <option value="lowest">수익률 낮은 순</option>
          <option value="name">종목명 순</option>
        </select>
      </div>
      {filtered && <div className="pos-filter-summary">
        <span role="status">{filters.outcome && outcomes.find(([key]) => key === filters.outcome)?.[1] + ' · '}
          {rows.length}종목 중 {visible.length}종목 표시</span>
        <button type="button" onClick={() => setFilters({ sort })}>필터 초기화</button>
      </div>}
      {visible.length > 0 ? <table className="pos-table" aria-label="종목별 현재가와 수익률">
        <thead><tr>
          <th scope="col" aria-sort={sort === 'name' ? 'ascending' : undefined}>종목</th>
          <th scope="col">현재가</th>
          <th scope="col" aria-sort={sort === 'name' ? undefined : sort === 'highest' ? 'descending' : 'ascending'}>
            <button type="button" title="수익률 정렬 순서를 바꿉니다"
              onClick={() => change({ sort: sort === 'highest' ? 'lowest' : 'highest' })}>
              수익률 <span aria-hidden="true">{sort === 'highest' ? '↓' : sort === 'lowest' ? '↑' : '↕'}</span>
            </button>
          </th>
          <th scope="col">평가손익</th><th scope="col">평균단가</th><th scope="col">보유 수량</th>
          <th scope="col">평가금액</th><th scope="col">봇 보유 기록</th>
        </tr></thead>
        <tbody>{visible.map(row => <PositionRow key={row.key} row={row} onChart={onChart} />)}</tbody>
      </table> : <div className="pos-empty">조건에 맞는 보유 종목이 없습니다.</div>}
    </section>
    <footer className="pos-notes">
      <span>수익률은 평균단가 대비 현재가의 변동률입니다. 계좌 합계는 총매입금액 기준이며 원화와 달러는 따로 계산합니다.</span>
      {botCount > 0 && <span>실거래·반자동 봇이 같은 종목을 보유하면 봇 기록을 함께 표시합니다. 직접 매수한 수량이 포함될 수 있습니다.</span>}
      {rows.some(row => row.rate === null) && <span className="pos-partial">통화, 현재가 또는 평균단가를 확인할 수 없는 항목은 ‘—’로 표시하고 합계에서 뺐습니다.</span>}
    </footer>
  </>
}

export default function PositionsView({ rows, snapshot, loading, error, onReload, onChart, pollSeconds }: PositionsProps) {
  const mock = snapshot?.mock === true
  const partial = !!snapshot?.warnings.length
  return (
    <div className="positions">
      <header className="pos-header">
        <div className="pos-title">
          <h2>실거래 현황</h2>
          {snapshot && <span className="pos-broker">{snapshot.broker === 'toss' ? '토스증권' : mock ? '키움 모의' : '키움 실전'}</span>}
        </div>
        <div className="pos-refresh">
          {snapshot && !mock && <span className="pos-updated">
            <time dateTime={snapshot.asOf}>{time.format(new Date(snapshot.asOf))} 조회</time>
            <small>{error ? '이전 조회 결과' : pollSeconds + '초마다 갱신'} · 한국시간</small>
          </span>}
          <button type="button" onClick={onReload} disabled={loading} aria-label="새로고침"
            title="증권사 보유 종목과 봇 기록을 다시 불러옵니다.">
            <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" aria-hidden="true">
              <path d="M21 4v6h-6M3 20v-6h6M4 9a8.5 8.5 0 0 1 15-3l2 4M20 15a8.5 8.5 0 0 1-15 3l-2-4" />
            </svg>
            {loading ? '조회 중' : '새로고침'}
          </button>
        </div>
      </header>
      {error && <p className="pos-notice" role="alert">{error} {snapshot
        ? '이전 조회 결과입니다. 가격과 수량이 달라졌을 수 있습니다.'
        : <Link to="/settings">증권사 연결 확인</Link>}</p>}
      {snapshot?.warnings.map(text => <p className="pos-notice" key={text} role="status">{text} 조회된 종목만 표시합니다.</p>)}
      {!snapshot && loading && <div className="pos-empty" role="status">실제 보유 종목을 조회하고 있습니다.</div>}
      {mock && <div className="pos-empty">
        <b>현재 키움 모의 계좌가 연결되어 있습니다.</b>
        <span>실거래 현황을 보려면 실전 계좌를 연결해 주세요.</span>
        <Link to="/settings">증권사 설정 열기 →</Link>
      </div>}
      {snapshot && !mock && (rows.length ? <Holdings rows={rows} onChart={onChart} />
        : <div className="pos-empty">
          <b>{partial ? '보유 내역을 모두 확인하지 못했습니다.' : '현재 실거래 계좌에 보유한 종목이 없습니다.'}</b>
          <span>모의투자와 아직 체결되지 않은 매수 주문은 표시하지 않습니다.</span>
          <Link to="/account">계좌와 주문 확인 →</Link>
        </div>)}
    </div>
  )
}
