import { useCallback, useMemo, useState } from 'react'
import { marketApi } from '../../api/market'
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
  const [selection, setSelection] = useState(() => options.slice(0, MAX).map(s => s.symbol))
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
  const key = requested.map(s => s.symbol).join(',')
  const { data, loading, error } = useMarketResource(key || null, load)
  const articles = useMemo(() => {
    const q = query.trim().toLowerCase()
    return (data?.news ?? []).filter(n => !q || [n.title, n.publisher, ...n.stocks.flatMap(s => [s.name, s.symbol])]
      .some(text => text.toLowerCase().includes(q)))
  }, [data, query])
  const select = (sym: string) => {
    if (selection.includes(sym)) setSelection(selection.filter(s => s !== sym))
    else if (candidates.length < MAX) setSelection([...candidates.map(s => s.symbol), sym])
  }
  const submit = () => {
    setRequested(candidates)
    setQuery('')
  }
  return (
    <>
      <section className="desk-card">
        <div className="desk-card-head">
          <h3>관심 뉴스와 일정 <small>{candidates.length} / {MAX}종목</small></h3>
          <button type="button" onClick={() => setSelection([])}>선택 해제</button>
          <button className="desk-primary" type="button" onClick={submit} disabled={!candidates.length || loading}>
            {loading ? '조회 중…' : `${candidates.length}종목 함께 조회`}
          </button>
        </div>
        <div className="brief-options" role="group" aria-label="뉴스를 조회할 종목">
          {options.map(s => <button type="button" key={s.symbol} aria-pressed={selection.includes(s.symbol)}
            title={s.symbol} disabled={!selection.includes(s.symbol) && candidates.length >= MAX}
            onClick={() => select(s.symbol)}>{s.name}</button>)}
        </div>
        {!data && <p className="desk-note">조회할 종목을 골라 주세요. 중복 기사는 한 번만 표시하고 관련 종목을 함께 보여줍니다.</p>}
        {data && <p className="desk-note">조회 결과 · {key.split(',').join(' · ')} · 한국 {quoteTime(data.at)}</p>}
        {error && <p className="desk-warning" role="alert">{error}</p>}
        {data && data.failed.length > 0 && <p className="desk-warning">조회 실패 · {data.failed.join(', ')}</p>}
        {data && data.noNews.length > 0 && <p className="desk-warning">뉴스 연결 실패 · {data.noNews.join(', ')}</p>}
        {data && data.unknown.length > 0 && <p className="desk-note">실적 발표일 미확인 · {data.unknown.join(', ')}</p>}
      </section>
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
              <div>{n.stocks.map(s => <button type="button" key={s.symbol} onClick={() => onSelect(s)}>{s.name}</button>)}</div>
            </li>)}
          </ol>
          <p className="desk-note">기사 시각은 한국 시간입니다. 매체가 제공한 종목 분류에 따라 관련성이 낮은 기사도 있을 수 있습니다.</p>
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
