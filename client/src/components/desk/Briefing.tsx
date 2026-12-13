import { useCallback, useMemo, useState } from 'react'
import { marketApi } from '../../api/market'
import { officialApi } from '../../api/official'
import { filingDigest, newsDay } from '../../lib/marketEvents'
import EventPrices from './EventPrices'
import FilingBrief from './FilingBrief'
import { MarketNews } from '../research/ResearchPanels'
import type { Market, WatchItem } from '../../api/types'
import { useNewsRefresh } from '../../hooks/useNewsRefresh'
import { useMarketResource } from '../../hooks/useMarketResource'
import { briefingRecord, loadHeadlines, upcoming, type HeadlineBatch } from '../../lib/briefing'
import { loadInPairs } from '../../lib/deskRequests'
import { researchTime, sourceName } from '../../lib/researchHub'

const MAX = 6

export default function Briefing({ market, options, onSelect }: {
  market: Market
  options: WatchItem[]
  onSelect: (stock: WatchItem) => void
}) {
  const [chosen, setSelection] = useState<string[] | null>(null)
  const [kind, setKind] = useState<'news' | 'filings'>('news')
  const [query, setQuery] = useState('')
  const selected = chosen ? options.filter(s => chosen.includes(s.symbol)) : options.slice(0, MAX)
  // The default selection and the watchlist may arrive in separate renders.
  // Reuse the same request when the six displayed instruments have not changed.
  const signature = JSON.stringify(selected.map(s => [s.market, s.symbol, s.name]))
  const requested = useMemo(() => selected, [signature])
  const selection = requested.map(s => s.symbol)
  const key = selection.join(',')
  const readNews = kind === 'news' && key ? key : null
  const load = useCallback((signal: AbortSignal, publish: (batch: HeadlineBatch) => void) =>
    loadHeadlines(requested, signal, publish, (stock, signal) => marketApi.news(stock.market, stock.symbol, signal)), [requested])
  const loadCalendar = useCallback(async (signal: AbortSignal) => {
    const results = await loadInPairs(requested, signal, async stock => {
      try {
        const data = await marketApi.research(stock.market, stock.symbol, signal)
        return { stock, record: briefingRecord(stock, data) }
      } catch {
        signal.throwIfAborted()
        return { stock, record: null }
      }
    })
    const records = results.flatMap(r => r.record ? [r.record] : [])
    return {
      failed: results.filter(r => !r.record).map(r => r.stock.symbol),
      unknown: records.filter(r => !r.marketDate || !r.earningsDate).map(r => r.stock.symbol),
      events: upcoming(records),
    }
  }, [requested])
  const loadFilings = useCallback(async (signal: AbortSignal) => {
    const readings = await loadInPairs(requested, signal, async stock => {
      try {
        return { stock, feed: await officialApi.filings(stock, signal) }
      } catch {
        signal.throwIfAborted()
        return { stock, feed: null }
      }
    })
    return filingDigest(readings)
  }, [requested])
  const news = useMarketResource(readNews, load)
  const calendar = useMarketResource(readNews, loadCalendar)
  const filings = useMarketResource(kind === 'filings' && key ? key : null, loadFilings)
  const { data } = news
  useNewsRefresh(news, !!data?.failed.length || !!data?.stale.length)
  const showMarket = kind === 'news' && (!news.loading || data?.completed === requested.length) && !data?.news.length
  const articles = useMemo(() => {
    const q = query.trim().toLowerCase()
    return (data?.news ?? []).filter(n => !q || [n.title, n.publisher, ...n.stocks.flatMap(s => [s.name, s.symbol])]
      .some(text => text.toLowerCase().includes(q)))
  }, [data, query])
  const choose = (symbols: string[] | null) => {
    setSelection(symbols)
    setKind('news')
    setQuery('')
  }
  const refresh = () => {
    if (kind === 'news') {
      news.reload()
      calendar.reload()
    } else setKind('news')
  }
  return (
    <>
      <section className="desk-card">
        <div className="desk-card-head brief-toolbar">
          <h3>뉴스와 일정 <small>{requested.length} / {MAX}종목</small></h3>
          {!!options.length && <button type="button" onClick={() => choose(key ? [] : null)}
            title={key ? '종목 선택을 모두 해제하고 시장 주요 뉴스를 봅니다.' : '목록 앞에서 최대 6종목을 선택합니다.'}>{key ? '시장 뉴스' : '관심종목 선택'}</button>}
          {!!key && <button className={kind === 'news' ? 'desk-primary' : ''} type="button" onClick={refresh} disabled={news.loading}
            aria-label={kind === 'news' && !news.loading ? '뉴스·일정 새로고침' : undefined}>
            {news.loading ? `조회 중 ${data?.completed ?? 0}/${requested.length}` : kind === 'filings' ? '뉴스·일정 보기' : '새로고침'}
          </button>}
          {!!key && <button type="button" className={kind === 'filings' ? 'desk-primary' : ''}
            onClick={() => kind === 'filings' ? filings.reload() : setKind('filings')} disabled={filings.loading}>
            {filings.loading ? '공시 조회 중…' : kind === 'filings' ? '공시 새로고침' : '공시 모아보기'}
          </button>}
        </div>
        {!!options.length && <div className="brief-options" role="group" aria-label="뉴스와 공시를 조회할 종목">
          {options.map(s => {
            const selected = selection.includes(s.symbol)
            return <button type="button" key={s.symbol} aria-pressed={selected}
              title={s.symbol} disabled={!selected && requested.length >= MAX}
              onClick={() => choose(selected ? selection.filter(x => x !== s.symbol) : [...selection, s.symbol])}>{s.name}</button>
          })}
        </div>}
        {!key && <p className="desk-note">{options.length ? '종목을 고르면 관련 기사와 일정을 바로 보여 드립니다.' : '관심종목이 없어 시장 뉴스를 보여 드립니다. 종목을 추가하면 관련 기사도 볼 수 있습니다.'}</p>}
        {filings.data && <p className="desk-note">공시 조회 · {selection.join(' · ')}</p>}
        {filings.error && <p className="desk-warning" role="alert">{filings.error}</p>}
        {news.error && <p className="desk-warning" role="alert">{news.error}</p>}
        {!!data?.failed.length && <p className="desk-warning" role="status">뉴스 연결 실패 · {data.failed.join(', ')} · 화면을 열어 두면 30초 뒤에 다시 확인합니다.</p>}
        {!!data?.empty.length && <p className="desk-note">최근 공개 기사 없음 · {data.empty.join(', ')}</p>}
        {!!data?.stale.length && <p className="desk-warning">갱신이 늦어져 이전 기사 표시 · {data.stale.join(', ')}</p>}
      </section>
      {filings.data && <FilingBrief key={key} data={filings.data} onSelect={onSelect} />}
      {kind === 'news' && <div className={key ? 'brief-columns' : 'brief-market'}>
        {showMarket ? <MarketNews market={market} /> : <section className="desk-card">
          <div className="desk-card-head brief-search">
            <h3>최근 기사 <small>{articles.length}건</small></h3>
            <input type="search" value={query} maxLength={80} onChange={e => setQuery(e.target.value)}
              placeholder="종목·제목·매체" aria-label="뉴스 필터" />
          </div>
          {articles.length === 0 && <p className="desk-empty" role="status">
            {news.loading ? '최근 기사를 불러오는 중…' : '검색 결과가 없습니다.'}
            {!news.loading && query && <button type="button" onClick={() => setQuery('')}>검색 지우기</button>}
          </p>}
          <ol className="brief-feed">
            {articles.map(n => <li key={n.key}>
              {n.href ? <a target="_blank" rel="noopener noreferrer" href={n.href}>{n.title} ↗</a> : <span className="brief-headline">{n.title}</span>}
              <small>{researchTime(n.published)} · {n.publisher} · {sourceName(n.source)}</small>
              <div className="brief-article-links">{n.stocks.map(s => {
                const day = newsDay(s.market, n.published)
                return <span key={s.symbol}>
                  <button type="button" onClick={() => onSelect(s)}>{s.name}</button>
                  {day && <EventPrices kind="기사" day={day} source={n.source} title={n.title} market={s.market} symbol={s.symbol} />}
                </span>
              })}</div>
            </li>)}
          </ol>
          <p className="desk-note">
            기사는 한국 시간으로 표시하고 화면을 보는 동안 3분마다 갱신합니다. 매체가 제공한 종목 분류에 따라 관련성이 낮은 기사도 있을 수 있습니다.
            {articles.some(n => !n.href && n.source !== 'mock') && ' 원문이 무료인지 확인할 수 없으면 제목만 표시합니다.'}
          </p>
        </section>}
        {!!key && <section className="desk-card">
          <h3>다가오는 일정 <small>시장 현지일</small></h3>
          {calendar.loading && <p className="desk-note" role="status">실적과 배당 일정을 확인하는 중…</p>}
          {calendar.error && <p className="desk-warning" role="alert">{calendar.error}</p>}
          {!!calendar.data?.failed.length && <p className="desk-warning">일정 조회 실패 · {calendar.data.failed.join(', ')}</p>}
          {!!calendar.data?.unknown.length && <p className="desk-note">실적 발표일 미확인 · {calendar.data.unknown.join(', ')}</p>}
          <ol className="brief-feed">
            {calendar.data?.events.map(e => <li key={e.stock.symbol + e.type}>
              <small>{e.date} · {e.today && '오늘 · '}{sourceName(e.source)} {e.stale && <em>재확인 필요</em>}</small>
              <span><button type="button" onClick={() => onSelect(e.stock)}>{e.stock.name}</button> {e.type}</span>
            </li>)}
          </ol>
          {calendar.data && !calendar.data.events.length && !calendar.data.failed.length && <p className="desk-empty">확인된 예정일이 없습니다.</p>}
          <p className="desk-note">발표일은 변경될 수 있습니다. 배당 조건은 기업 공시에서 확인하세요.</p>
        </section>}
      </div>}
    </>
  )
}
