import { useCallback, useMemo, useState } from 'react'
import { marketApi } from '../../api/market'
import { officialApi } from '../../api/official'
import { filingDigest, newsDay } from '../../lib/marketEvents'
import EventPrices from './EventPrices'
import FilingBrief from './FilingBrief'
import type { WatchItem } from '../../api/types'
import { useMarketResource } from '../../hooks/useMarketResource'
import { briefingRecord, combineHeadlines, upcoming } from '../../lib/briefing'
import { loadInPairs } from '../../lib/deskRequests'
import { quoteTime } from '../../lib/marketDesk'
import { researchTime, sourceName } from '../../lib/researchHub'

const MAX = 6

export default function Briefing({ options, onSelect }: {
  options: WatchItem[]
  onSelect: (stock: WatchItem) => void
}) {
  const [chosen, setSelection] = useState<string[] | null>(null)
  const selection = chosen ?? options.slice(0, MAX).map(s => s.symbol)
  const [kind, setKind] = useState<'news' | 'filings'>('news')
  const [requested, setRequested] = useState<WatchItem[]>([])
  const [query, setQuery] = useState('')
  const candidates = options.filter(s => selection.includes(s.symbol))
  const load = useCallback(async (signal: AbortSignal) => {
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
      noNews: records.filter(r => r.newsSource === 'unavailable').map(r => r.stock.symbol),
      unknown: records.filter(r => !r.marketDate || !r.earningsDate).map(r => r.stock.symbol),
      news: combineHeadlines(records), events: upcoming(records), at: Date.now(),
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
  const key = requested.map(s => s.symbol).join(',')
  const current = key === candidates.map(s => s.symbol).join(',')
  const news = useMarketResource(kind === 'news' && current && key ? key : null, load)
  const filings = useMarketResource(kind === 'filings' && current && key ? key : null, loadFilings)
  const { data } = news
  const { loading, error } = kind === 'news' ? news : filings
  const articles = useMemo(() => {
    const q = query.trim().toLowerCase()
    return (data?.news ?? []).filter(n => !q || [n.title, n.publisher, ...n.stocks.flatMap(s => [s.name, s.symbol])]
      .some(text => text.toLowerCase().includes(q)))
  }, [data, query])
  const select = (sym: string) => {
    if (selection.includes(sym)) setSelection(selection.filter(s => s !== sym))
    else if (candidates.length < MAX) setSelection([...candidates.map(s => s.symbol), sym])
  }
  const submit = (type: 'news' | 'filings') => {
    setKind(type)
    setRequested(candidates)
    setQuery('')
  }
  return (
    <>
      <section className="desk-card">
        <div className="desk-card-head">
          <h3>뉴스·공시와 일정 <small>{candidates.length} / {MAX}종목</small></h3>
          <button type="button" onClick={() => setSelection(candidates.length ? [] : null)}>{candidates.length ? '선택 해제' : '앞에서 선택'}</button>
          <button className={kind === 'news' ? 'desk-primary' : ''} type="button"
            onClick={() => submit('news')} disabled={!candidates.length || loading}>
            {loading && kind === 'news' ? '뉴스 조회 중…' : '뉴스·일정 조회'}
          </button>
          <button type="button" className={kind === 'filings' ? 'desk-primary' : ''}
            onClick={() => submit('filings')} disabled={!candidates.length || loading}>
            {loading && kind === 'filings' ? '공시 조회 중…' : '공시 모아보기'}
          </button>
        </div>
        <div className="brief-options" role="group" aria-label="뉴스와 공시를 조회할 종목">
          {options.map(s => <button type="button" key={s.symbol} aria-pressed={selection.includes(s.symbol)}
            title={s.symbol} disabled={!selection.includes(s.symbol) && candidates.length >= MAX}
            onClick={() => select(s.symbol)}>{s.name}</button>)}
        </div>
        {!data && !filings.data && !loading && <p className="desk-note">최대 6종목을 고른 뒤 뉴스·일정이나 공시를 조회하세요. 같은 기사는 한 번만 표시합니다.</p>}
        {filings.data && <p className="desk-note">공시 조회 · {key.split(',').join(' · ')}</p>}
        {data && <p className="desk-note">조회 결과 · {key.split(',').join(' · ')} · 한국 {quoteTime(data.at)}</p>}
        {error && <p className="desk-warning" role="alert">{error}</p>}
        {data && data.failed.length > 0 && <p className="desk-warning">조회 실패 · {data.failed.join(', ')}</p>}
        {data && data.noNews.length > 0 && <p className="desk-warning">뉴스 연결 실패 · {data.noNews.join(', ')}</p>}
        {data && data.unknown.length > 0 && <p className="desk-note">실적 발표일 미확인 · {data.unknown.join(', ')}</p>}
      </section>
      {filings.data && <FilingBrief key={key} data={filings.data} onSelect={onSelect} />}
      {data && <div className="brief-columns">
        <section className="desk-card">
          <div className="desk-card-head">
            <h3>최근 기사 <small>{articles.length}건</small></h3>
            <input type="search" value={query} maxLength={80} onChange={e => setQuery(e.target.value)}
              placeholder="종목·제목·매체 찾기" aria-label="뉴스 필터" />
          </div>
          {articles.length === 0 && <p className="desk-empty">{query ? '검색 결과가 없습니다.' : '이번 조회에서 확인된 기사가 없습니다.'}</p>}
          <ol className="brief-feed">
            {articles.map(n => <li key={n.key}>
              <small>{researchTime(n.published)} · {n.publisher} · {sourceName(n.source)}</small>
              {n.href ? <a target="_blank" rel="noopener noreferrer" href={n.href}>{n.title} ↗</a> : <span>{n.title}</span>}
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
            기사 시각은 한국 시간입니다. 매체가 제공한 종목 분류에 따라 관련성이 낮은 기사도 있을 수 있습니다.
            {articles.some(n => !n.href && n.source !== 'mock') && ' 원문이 무료인지 확인할 수 없으면 제목만 표시합니다.'}
          </p>
        </section>
        <section className="desk-card">
          <h3>다가오는 일정 <small>시장 현지일</small></h3>
          <ol className="brief-feed">
            {data.events.map(e => <li key={e.stock.symbol + e.type}>
              <small>{e.date} · {e.today && '오늘 · '}{sourceName(e.source)} {e.stale && <em>재확인 필요</em>}</small>
              <span><button type="button" onClick={() => onSelect(e.stock)}>{e.stock.name}</button> {e.type}</span>
            </li>)}
          </ol>
          {!data.events.length && <p className="desk-empty">확인된 예정일이 없습니다.</p>}
          <p className="desk-note">발표일은 변경될 수 있습니다. 배당 조건은 기업 공시에서 확인하세요.</p>
        </section>
      </div>}
    </>
  )
}
