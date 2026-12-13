import { useEffect, useMemo, useRef, useState } from 'react'
import { useVisibleTime } from '../hooks/useVisibleTime'
import { Link, useNavigate, useSearchParams } from 'react-router-dom'
import { marketApi } from '../api/market'
import type { WatchItem, WatchQuote } from '../api/types'
import { priceFormatter } from '../components/chart/format'
import { FeatureGuideBox } from '../components/GuideBox'
import { FEATURE_GUIDES } from '../lib/featureGuides'
import MarketBar from '../components/dashboard/MarketBar'
import Briefing from '../components/desk/Briefing'
import EventPrices from '../components/desk/EventPrices'
import { newsDates, newsDay } from '../lib/marketEvents'
import MarketMonitor from '../components/desk/MarketMonitor'
import PriceHistory from '../components/desk/PriceHistory'
import StockScreen from '../components/desk/StockScreen'
import PriceAlerts from '../components/desk/PriceAlerts'
import PositionPlanner from '../components/desk/PositionPlanner'
import { FilingsPanel, FinancialsPanel } from '../components/research/OfficialPanels'
import { FundamentalsPanel, MacroPanel, MarketNews, NewsPanel, useStockResearch } from '../components/research/ResearchPanels'
import EconomyPanel from '../components/research/EconomyPanel'
import TreasuryPanel from '../components/research/TreasuryPanel'
import { useMarketData } from '../context/MarketDataContext'
import { useMarketResource } from '../hooks/useMarketResource'
import { collectMarketBotSymbols } from '../lib/botFunding'
import { changeOf, deskPath, deskRows, deskSection, deskSections, direction, mergeUniverse, priceOf, quoteTime, reportedTime, signed, staleQuote, stockKey } from '../lib/marketDesk'
import { sourceName } from '../lib/researchHub'
import '../components/desk/desk.css'

function openSearch() {
  window.dispatchEvent(new Event('mt:search'))
}

function QuoteStrip({ stock, quote, stale }: { stock: WatchItem; quote?: WatchQuote; stale: boolean }) {
  const { watchlist, watchlistReady, saveWatchlist, refreshMarketQuotes, refreshingQuotesByMarket } = useMarketData()
  const { market, symbol } = stock
  const price = priceOf(quote)
  const change = stale ? null : changeOf(quote)
  const reported = reportedTime(quote)
  const fmt = priceFormatter(market)
  const show = (p?: number | null) => p != null && p > 0 && Number.isFinite(p) ? fmt(p) : '—'
  const watching = watchlist.some(s => s.market === market && s.symbol === symbol)
  const name = quote?.name || stock.name || stock.symbol
  const error = quote?.error ? '조회 실패' : stale ? '갱신 지연' : price === null ? '수신 대기' : ''
  return (
    <div className="desk-quote">
      <div className="desk-quote-main">
        <div className="desk-identity">
          <h2 title={name}>{name}</h2>
          <span>{market} · {symbol}</span>
        </div>
        <div className="desk-spot">
          <b>{show(price)} <small>{market === 'KR' ? '원' : '달러'}</small></b>
          <span className={direction(change)} title="전일 종가와 비교한 등락률입니다.">{signed(change)}</span>
        </div>
        <dl className="desk-ohlc">
          <div><dt>전일</dt><dd>{show(quote?.prev_close)}</dd></div>
          <div><dt>시가</dt><dd>{show(quote?.open)}</dd></div>
          <div><dt>고가</dt><dd>{show(quote?.high)}</dd></div>
          <div><dt>저가</dt><dd>{show(quote?.low)}</dd></div>
        </dl>
        <div className="desk-quote-actions">
          <button type="button" disabled={watching || !watchlistReady}
            onClick={() => { void saveWatchlist([...watchlist, { market, symbol, name }]) }}>
            {watching ? '★ 관심종목' : '＋ 관심 추가'}
          </button>
          <Link to="/">상세 차트 ↗</Link>
        </div>
      </div>
      <div className="desk-origin">
        <span className={quote?.provider === 'mock' ? 'demo-source' : ''}>{sourceName(quote?.provider)}</span>
        <span title="실제 체결 시각과 다를 수 있습니다.">{quote?.receivedAt ? `한국 ${quoteTime(quote.receivedAt)} 조회` : '시세 확인 중'}</span>
        {reported ? <span>한국 {reported} 기준</span> :
          price != null && quote?.provider !== 'mock' && <span>원본 시각 미제공</span>}
        {error && <strong>{error}</strong>}
        {price !== null && !error && change === null && <strong>기준가 없음</strong>}
        <button type="button" disabled={refreshingQuotesByMarket[market]}
          onClick={() => { void refreshMarketQuotes(market, true) }}>시세 재조회</button>
      </div>
    </div>
  )
}

function Summary({ stock }: { stock: WatchItem }) {
  const { data, loading, error, reload, news } = useStockResearch(stock.market, stock.symbol)
  const feed = news.data
  const [day, setDay] = useState<string | null>(null)
  const chart = useRef<HTMLDivElement>(null)
  const dates = useMemo(() => newsDates(stock.market, feed?.news ?? []), [stock.market, feed?.news])
  const selected = dates.some(d => d.day === day) ? day : null
  const timeline = feed && { days: dates, selected, change: setDay, source: feed.source }
  const jumpToChart = () => {
    const plot = chart.current?.querySelector<SVGSVGElement>('.trend-chart svg')
    const destination = plot ?? chart.current?.querySelector<HTMLElement>('.desk-price-chart')
    plot?.focus({ preventScroll: true })
    destination?.scrollIntoView({ block: 'center' })
  }
  const controls = dates.length > 0 && <>
    <div className="desk-news-days">
      <label>현지 날짜
        <select aria-label="시장 현지 날짜로 기사 선택" value={selected ?? ''} onChange={e => setDay(e.target.value || null)}>
          <option value="">전체 기사</option>
          {dates.map(d => <option key={d.day} value={d.day}>{d.day} · {d.count}건</option>)}
        </select>
      </label>
      {selected && <button type="button" onClick={() => setDay(null)}>전체 보기</button>}
    </div>
    {selected && <button type="button" className="desk-news-jump" onClick={jumpToChart}>{selected} 차트 보기 ↑</button>}
  </>
  return (
    <div className="desk-summary" ref={chart}>
      <PriceHistory stock={stock} news={timeline ?? undefined} />
      <div className="desk-research-status">
        <h3>기업 정보와 뉴스</h3>
        <button type="button" disabled={loading} onClick={reload}>{loading ? '자료 조회 중…' : '다시 조회'}</button>
        {error && <p role="alert" className="desk-warning">{error}</p>}
      </div>
      <NewsPanel {...news} data={selected && feed ? { ...feed, news: feed.news.filter(n => newsDay(stock.market, n.published_at) === selected) } : feed}
        controls={controls} action={n => {
          const date = newsDay(stock.market, n.published_at)
          return date && feed && <EventPrices kind="기사" day={date} market={stock.market} symbol={stock.symbol}
            title={n.title} source={feed.source} />
        }} />
      {(!news.loading || feed) && !feed?.news.length && <MarketNews market={stock.market} />}
      {data && <FundamentalsPanel data={data} />}
    </div>
  )
}

function MacroView() {
  const { data, loading, error, reload } = useMarketResource('macro', marketApi.macro)
  return (
    <div className="desk-macro">
      <div>
        <div className="desk-card-head">
          <h3>시장 지표</h3>
          <button type="button" disabled={loading} onClick={reload}>{loading ? '조회 중…' : '다시 조회'}</button>
        </div>
        {error && <p className="desk-warning" role="alert">{error}</p>}
        {data && <MacroPanel snapshot={data} />}
      </div>
      <EconomyPanel />
      <TreasuryPanel />
    </div>
  )
}

export default function MarketDeskPage() {
  const { activeMarket: market, setActiveMarket, watchlist, bots, quotesByMarket, selectedByMarket,
    setSelectedForMarket, refreshMs, brokerRevision, watchlistReady, watchlistError, quotesErrorByMarket, overview } = useMarketData()
  const [params] = useSearchParams()
  const navigate = useNavigate()
  const view = deskSection(params.get('view'))
  const [showList, setShowList] = useState(false)
  const tick = useVisibleTime()
  const stocks = useMemo(() => mergeUniverse(market, watchlist, collectMarketBotSymbols(bots, market)), [market, watchlist, bots])
  const current = selectedByMarket[market]
  const fallback = stocks[0]
  const stock = current ?? fallback ?? null
  const options = useMemo(() => stock ? [stock, ...stocks.filter(s => s.symbol !== stock.symbol)] : [], [stock, stocks])
  const quotes = quotesByMarket[market]
  const now = useMemo(() => Math.max(tick, Date.now()), [quotes, tick])
  const ttl = refreshMs ? Math.max(60_000, refreshMs * 3) : 120_000
  const marketOpen = overview?.status[market]?.open === true
  const failed = !!quotesErrorByMarket[market]
  const rows = useMemo(() => deskRows(stocks, quotes, now, ttl, marketOpen, failed), [stocks, quotes, now, ttl, marketOpen, failed])
  const quote = stock ? quotes[stock.symbol] : undefined
  const stale = staleQuote(quote, now, ttl, marketOpen, failed)
  const selectedKey = stock ? stockKey(stock) : market
  useEffect(() => {
    if (!current && fallback) setSelectedForMarket(market, { market, name: fallback.name, symbol: fallback.symbol })
  }, [current, fallback, market, setSelectedForMarket])
  const select = (item: WatchItem) => {
    setSelectedForMarket(market, { market, name: item.name, symbol: item.symbol })
    setShowList(false)
    if (view === 'briefing' || view === 'macro' || view === 'screen') navigate('/desk')
  }
  return (
    <div className="market-desk">
      <MarketBar />
      <header className="desk-heading">
        <h1>마켓 데스크</h1>
        <div className="desk-segments" role="group" aria-label="시장 선택">
          {(['KR', 'US'] as const).map(m => <button type="button" key={m} aria-pressed={m === market}
            onClick={() => setActiveMarket(m)}>{m === 'KR' ? '국내' : '미국'}</button>)}
        </div>
        <button type="button" className="desk-toggle" aria-controls="desk-monitor" aria-expanded={showList}
          onClick={() => setShowList(!showList)}>내 종목 {showList ? '접기' : stocks.length}</button>
        <button type="button" className="desk-find" onClick={openSearch}>종목 검색</button>
      </header>
      <FeatureGuideBox guide={FEATURE_GUIDES.desk} />
      <div className="desk-frame">
        <div id="desk-monitor" className={showList ? 'monitor-pod is-open' : 'monitor-pod'}>
          <MarketMonitor key={market} market={market} rows={rows} selected={stock} onSelect={select} onSearch={openSearch} now={now} />
        </div>
        <div className="desk-detail" key={brokerRevision}>
          {watchlistError && <p className="desk-warning">{watchlistError}</p>}
          {view !== 'briefing' && stock && <QuoteStrip stock={stock} quote={quote} stale={stale} />}
          <nav className="desk-sections" aria-label="마켓 데스크 메뉴">
            {deskSections.map(s => <Link key={s.id} to={deskPath(s.id)} aria-current={view === s.id ? 'page' : undefined}>{s.name}</Link>)}
          </nav>
          {view === 'macro' ? <MacroView /> : view === 'tools' ? <>
            <PriceAlerts stock={stock} />
            {stock && <PositionPlanner key={selectedKey} stock={stock} quote={quote} stale={stale} />}
          </> : view === 'briefing' ? (
            !stock && !watchlistReady && !watchlistError ? <p role="status" className="desk-note">관심종목을 확인하는 중…</p> :
              <Briefing key={market} market={market} options={options} onSelect={select} />
          ) : !stock ? (
            <div className="desk-empty desk-card">
              <h3>{market === 'KR' ? '국내' : '미국'} 종목을 골라 주세요</h3>
              <p>관심종목에 추가하면 다음에도 바로 볼 수 있습니다.</p>
              <button type="button" className="desk-primary" onClick={openSearch}>종목 찾기</button>
            </div>
          ) : view === 'screen' ? (
            <StockScreen key={market} market={market} options={options} openStock={select} />
          ) : view === 'disclosures' ? (
            <div className="desk-disclosures" key={selectedKey}>
              <FilingsPanel market={market} symbol={stock.symbol} />
              <FinancialsPanel market={market} symbol={stock.symbol} />
            </div>
          ) : view === 'compare' ? (
            <PriceHistory key={selectedKey} stock={stock} compare options={stocks} />
          ) : <Summary key={selectedKey} stock={stock} />}
        </div>
      </div>
    </div>
  )
}
