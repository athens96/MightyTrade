import { useCallback, useState, type ReactNode } from 'react'
import { officialApi, type Feed, type Filing, type Statement } from '../../api/official'
import type { Market } from '../../api/types'
import { useMarketResource } from '../../hooks/useMarketResource'
import { filterFilings, financialMetrics, sourceProblems, yearChange } from '../../lib/official'
import { researchTime, sourceName } from '../../lib/researchHub'
import { compact } from '../chart/format'
import EventPrices from '../desk/EventPrices'
import './official.css'

interface CompanyProps { market: Market; symbol: string }

interface Reading<T> {
  data: Feed<T> | null
  loading: boolean
  error: string
  reload: () => void
}

export function OfficialPanel<T>({ reading, title, children, link }: {
  reading: Reading<T>
  title: string
  children: (data: T) => ReactNode
  link?: string | null
}) {
  const { data, error, loading, reload } = reading
  return (
    <section className="official-panel" aria-busy={loading}>
      <div className="official-heading">
        <h3>{title}</h3>
        {link && <a href={link} target="_blank" rel="noopener noreferrer">공식 사이트 ↗</a>}
        <button type="button" disabled={loading} onClick={reload} title="서버에서 제공하는 최신 공식 자료를 다시 확인합니다.">
          {loading ? '조회 중…' : error ? '재시도' : '새로고침'}
        </button>
      </div>
      {error && <p className="official-warning" role="alert">{error}{data && ' 이전 자료를 표시합니다.'}</p>}
      {!data && loading && <p className="official-note" role="status">공식 자료를 조회하고 있습니다…</p>}
      {data && <>
        <div className="official-source">
          <span className={data.status === 'mock' ? 'official-example' : undefined}>{sourceName(data.source)}</span>
          {data.received_at && <span>{researchTime(data.received_at)} 조회 · 한국 시간</span>}
        </div>
        {data.status === 'stale' && <p className="official-warning">제공처에서 새 자료를 받지 못해 이전 자료를 표시합니다.</p>}
        {data.status === 'mock' || data.status === 'ready' || data.status === 'stale'
          ? children(data.data)
          : <p className="official-note">{sourceProblems[data.status]}</p>}
      </>}
    </section>
  )
}

function FilingList({ items, market, symbol, source }: CompanyProps & { items: Filing[]; source: string }) {
  const [search, setSearch] = useState('')
  const [amended, setAmended] = useState(false)
  if (!items.length) return <p className="official-note">최근 1년 동안 확인된 공시가 없습니다.</p>
  const shown = filterFilings(items, search, amended)
  return (
    <>
      <div className="filing-filters">
        <input type="search" value={search} onChange={e => setSearch(e.target.value)} placeholder="보고서명·날짜 검색" aria-label="가져온 공시 검색" />
        <label><input type="checkbox" checked={amended} onChange={e => setAmended(e.target.checked)} /> 정정만</label>
        <span aria-live="polite">{shown.length} / {items.length}건</span>
      </div>
      {!shown.length && <p className="official-note">조건과 맞는 공시가 없습니다.</p>}
      <ul className="filing-list">
        {shown.map(item => (
          <li key={item.url ?? JSON.stringify([item.filed, item.title, item.kind, item.details])}>
            <time dateTime={item.filed}>{item.filed}</time>
            <div>
              <div className="filing-title">
                <span>{item.kind}</span>{item.amended && <em>정정</em>}
                {item.url ? <a href={item.url} target="_blank" rel="noopener noreferrer">{item.title} ↗</a> : item.title}
                <EventPrices kind="공시" market={market} symbol={symbol} source={source} title={item.title} day={item.filed} />
              </div>
              {item.details && <small>{item.details}</small>}
            </div>
          </li>
        ))}
      </ul>
      <p className="official-note">현지 접수일 순으로 최근 1년 중 최대 40건을 표시합니다. 정정본은 원문을 함께 확인하세요.</p>
    </>
  )
}

function StatementTable({ data }: { data: Statement | null }) {
  if (!data?.periods.length) return <p className="official-note">비교할 수 있는 연간 재무제표가 없습니다. 공시 원문에서 확인하세요.</p>
  const unit = data.currency === 'KRW' ? '원' : '달러'
  return (
    <>
      <div className="official-subhead">{data.basis} · 연간 · {unit} 기준</div>
      <div className="official-scroll" tabIndex={0} role="region" aria-label="연간 재무 비교 표">
        <table className="official-table">
          <thead>
            <tr>
              <th scope="col">결산일</th>
              {data.periods.map(p => (
                <th key={p.period_end} scope="col">
                  {p.url
                    ? <a href={p.url} title={p.filed ? `${p.filed} 접수 원문 보기` : '공식 보고서 보기'} target="_blank" rel="noopener noreferrer">{p.period_end} ↗</a>
                    : p.period_end}
                </th>
              ))}
              <th scope="col">전년 대비</th>
            </tr>
          </thead>
          <tbody>
            {financialMetrics.filter(m => data.periods.some(p => m.value(p) !== null)).map(m => (
              <tr key={m.label}>
                <th scope="row" title={m.help}>{m.label}</th>
                {data.periods.map(p => {
                  const value = m.value(p)
                  const amount = m.unit === 'amount'
                  return <td key={p.period_end} title={value == null ? '자료 없음' : `${value.toLocaleString('ko-KR')} ${amount ? unit : '%'}`}>
                    {value === null ? '—' : amount ? compact(value) : `${value.toFixed(1)}%`}
                  </td>
                })}
                <td>{yearChange(m, data.periods)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      <p className="official-note">
        {data.periods.some(p => p.url) && '링크가 있는 결산일을 누르면 보고서가 열립니다. '}전년 대비는 최근 두 해의 차이입니다.
        비율은 %p로 표시하며, 전년 금액이 0 이하이거나 기간이 맞지 않으면 증감률을 비워 둡니다.
      </p>
    </>
  )
}

export function FilingsPanel({ market, symbol }: CompanyProps) {
  const load = useCallback((signal: AbortSignal) => officialApi.filings({ market, symbol }, signal), [market, symbol])
  const reading = useMarketResource(`${market}:${symbol}`, load)
  return (
    <OfficialPanel<Filing[]> reading={reading} title="기업 공시" link={reading.data?.searchUrl}>
      {items => <FilingList key={reading.key} items={items} market={market} symbol={symbol} source={reading.data?.source ?? ''} />}
    </OfficialPanel>
  )
}

export function FinancialsPanel({ market, symbol }: CompanyProps) {
  const load = useCallback((signal: AbortSignal) => officialApi.financials({ market, symbol }, signal), [market, symbol])
  const reading = useMarketResource(`${market}:${symbol}`, load)
  return (
    <OfficialPanel<Statement | null> reading={reading} title="연간 재무제표" link={reading.data?.searchUrl}>
      {data => <StatementTable data={data} />}
    </OfficialPanel>
  )
}
