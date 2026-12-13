import { useState } from 'react'
import type { WatchItem } from '../../api/types'
import { filingDigest, findDisclosures } from '../../lib/marketEvents'
import { researchTime, sourceName } from '../../lib/researchHub'
import EventPrices from './EventPrices'

const PAGE = 20

export default function FilingBrief({ data, onSelect }: {
  data: ReturnType<typeof filingDigest>
  onSelect: (company: WatchItem) => void
}) {
  const [filter, setFilter] = useState('')
  const [amended, setAmended] = useState(false)
  const [limit, setLimit] = useState(PAGE)
  const rows = findDisclosures(data.items, filter, amended)
  return (
    <section className="desk-card filing-brief">
      <div className="desk-card-head">
        <h3>관심종목 공시 <small>{rows.length} / {data.items.length}건</small></h3>
        <input type="search" aria-label="관심 공시 검색" maxLength={90} placeholder="종목·보고서명·날짜"
          value={filter} onChange={e => { setFilter(e.target.value); setLimit(PAGE) }} />
        <label><input type="checkbox" checked={amended} onChange={e => {
          setAmended(e.target.checked)
          setLimit(PAGE)
        }} /> 정정만</label>
      </div>
      {data.missing.map(({ stock, issue, url }) => <p className="desk-warning" key={stock.symbol}>
        {stock.name} · {issue} {url && <a href={url} target="_blank" rel="noopener noreferrer">공식 사이트 ↗</a>}
      </p>)}
      {!!data.empty.length && <p className="desk-note">확인된 공시 없음 · {data.empty.join(', ')}</p>}
      {data.items.length > 0 && <>
        <p className="desk-note">최근 1년 중 회사별 최대 40건입니다. 접수일은 현지 날짜, 조회 시각은 한국 시간입니다. 정정본은 원문과 함께 확인하세요.</p>
        {rows.length === 0 && <p className="desk-empty">조건과 일치하는 공시가 없습니다.</p>}
        <ol className="brief-feed">
          {rows.slice(0, limit).map(({ key, stock, filing: f, stale, source, received }) => (
            <li key={key}>
              <div className="event-byline">
                <time dateTime={f.filed}>{f.filed}</time>
                <button type="button" onClick={() => onSelect(stock)}>{stock.name} · {stock.symbol}</button>
                <span>{f.kind}</span>
                {f.amended && <em>정정</em>}
                {stale && <em>이전 자료</em>}
              </div>
              <div>{f.url ? <a href={f.url} target="_blank" rel="noopener noreferrer">{f.title} ↗</a> : <b>{f.title}</b>}
                {f.details && <small> · {f.details}</small>}</div>
              <div className="event-byline">
                <EventPrices market={stock.market} symbol={stock.symbol} source={source} kind="공시" title={f.title} day={f.filed} />
                <small>{sourceName(source)} · {researchTime(received)} 조회</small>
              </div>
            </li>
          ))}
        </ol>
        {rows.length > limit && <button type="button" onClick={() => setLimit(limit + PAGE)}>
          다음 {Math.min(PAGE, rows.length - limit)}건 더 보기
        </button>}
      </>}
    </section>
  )
}
