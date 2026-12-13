import { useCallback, type ReactNode } from 'react'
import { marketApi, type MacroSnapshot, type NewsFeed, type StockResearch } from '../../api/market'
import type { Market } from '../../api/types'
import { useNewsRefresh } from '../../hooks/useNewsRefresh'
import { useMarketResource } from '../../hooks/useMarketResource'
import { earningsDdayBadge, formatRatio, formatSignedPct, macroMovement, macroTone, researchTime, safeHttpUrl, sourceName } from '../../lib/researchHub'
import { compact, priceFormatter } from '../chart/format'

function changeClass(value?: number | null) {
  return value == null || !Number.isFinite(value) || value === 0 ? 'muted' : value > 0 ? 'up' : 'down'
}

export function MacroPanel({ snapshot }: { snapshot: MacroSnapshot }) {
  return (
    <section className="research-card">
      <div className="research-card-head">
        <b>시장 변동성</b>
        <span className={`risk-audit-badge ${macroTone(snapshot.temperature)}`} title={snapshot.summary}>
          {snapshot.temperature_label}
        </span>
      </div>
      <div className="research-macro-grid">
        {snapshot.indicators.map(ind => (
          <div key={ind.id} className="research-kv" title={ind.help}>
            <span className="muted small">{ind.name}</span>
            <b>
              {ind.value == null ? '확인 불가' : `${ind.value.toLocaleString('ko-KR')}${ind.unit}`}{' '}
              {ind.value != null && (
                <small className={changeClass(ind.id === 'us10y' ? ind.change_bp : ind.change_pct)}>
                  {macroMovement(ind)}
                </small>
              )}
            </b>
            {ind.value != null && <small className={ind.stale ? 'research-late' : 'muted'}>
              {ind.stale && '지연 · '}{researchTime(ind.as_of)}
            </small>}
          </div>
        ))}
      </div>
      <small className="research-origin">{sourceName(snapshot.source)} · 일봉 기준 시각(한국) · 1bp는 0.01%p</small>
    </section>
  )
}

export function FundamentalsPanel({ data }: { data: StockResearch }) {
  const e = data.earnings
  const badge = earningsDdayBadge(e.days_until_earnings, e.next_earnings_date)
  const format = priceFormatter(data.market)
  const currency = data.market === 'KR' ? '원' : '달러'
  const hasRange = e.year_high != null && e.year_low != null
  return (
    <section className="research-card">
      <div className="research-card-head">
        <b>실적 발표일</b>
        <span className={`research-badge ${e.date_stale ? 'muted' : badge.tone}`} title={e.date_stale ? '하루 넘게 확인하지 못한 일정입니다.' : badge.help}>{badge.text}</span>
      </div>
      <small className={e.date_stale ? 'research-late' : 'research-origin'}>
        {sourceName(e.date_source)}{e.date_stale && ' · 재확인 필요'}
        {e.date_updated_at && ` · ${researchTime(e.date_updated_at)} 조회`}
        {data.market_date && ` · 현지 ${data.market_date} 기준`}
      </small>
      <div className="research-macro-grid">
        <div className="research-kv" title="이날 새로 사면 이번 배당을 받을 수 없습니다. 세부 조건은 기업 공시에서 확인하세요.">
          <span className="muted small">배당락일</span>
          <b>{e.ex_dividend_date ?? '-'}</b>
        </div>
        <div className="research-kv" title="전체 상장 주식의 시장 가치입니다.">
          <span className="muted small">시가총액</span>
          <b>{e.market_cap == null ? '-' : `${compact(e.market_cap)} ${currency}`}</b>
        </div>
        <div className="research-kv" title="전년 같은 기간에 비해 매출이 얼마나 변했는지 표시합니다.">
          <span className="muted small">매출 성장률</span>
          <b className={changeClass(e.revenue_growth_pct)}>{formatSignedPct(e.revenue_growth_pct)}</b>
        </div>
        <div className="research-kv" title="전년 같은 기간에 비해 이익이 얼마나 변했는지 표시합니다.">
          <span className="muted small">이익 성장률</span>
          <b className={changeClass(e.eps_growth_pct)}>{formatSignedPct(e.eps_growth_pct)}</b>
        </div>
        <div className="research-kv" title="주가가 주당 이익과 주당 순자산의 몇 배인지 보여줍니다.">
          <span className="muted small">PER / PBR</span>
          <b>{formatRatio(e.per, '배')} / {formatRatio(e.pbr, '배')}</b>
        </div>
        <div className="research-kv" title={e.roe_estimated ? '주당 이익을 주당 순자산으로 나눠 추정한 수익률입니다. 공시된 자기자본이익률과 다를 수 있습니다.' : '자기자본 대비 이익률과 주가 대비 연간 배당금 비율입니다.'}>
          <span className="muted small">ROE{e.roe_estimated && '(추정)'} / 배당률</span>
          <b>{formatRatio(e.roe, '%')} / {formatRatio(e.dividend_yield_pct, '%')}</b>
        </div>
        {hasRange && <div className="research-kv">
          <span className="muted small">52주 최저 ~ 최고</span>
          <b>{format(e.year_low!)} ~ {format(e.year_high!)} {currency}</b>
        </div>}
        {e.target_mean != null && <div className="research-kv" title="외부 분석가들의 목표 주가 평균입니다. 실제 가격과 다를 수 있습니다.">
          <span className="muted small">목표가 평균{e.analyst_count != null && ` · ${e.analyst_count}명`}</span>
          <b>{format(e.target_mean)} {currency}</b>
          {e.target_date && <small className="muted">{e.target_date} 기준</small>}
        </div>}
      </div>
      <small className="research-origin">
        재무 {sourceName(data.sources?.fundamentals ?? data.source)}
        {data.fundamentals_at && ` · ${researchTime(data.fundamentals_at)} 조회`}
        {' · '}일정·성장률 {sourceName(data.sources?.calendar ?? data.source)}
      </small>
    </section>
  )
}

export function NewsPanel({ data, loading, error, reload, heading = '관련 뉴스', action, controls }: {
  controls?: ReactNode
  data: NewsFeed | null
  loading: boolean
  error: string
  reload: () => void
  heading?: string
  action?: (item: NewsFeed['news'][number]) => ReactNode
}) {
  const unavailable = data?.source === 'unavailable'
  return (
    <section className="research-card" aria-busy={loading}>
      <div className="research-card-head">
        <b>{heading}</b>
        {data && <span className="muted small">{sourceName(data.source)}{!unavailable && ` · ${data.news.length}건`}</span>}
        {loading ? <small role="status">뉴스 조회 중…</small> :
          <button type="button" className="small" onClick={reload}>{error || !data?.news.length ? '뉴스 다시 시도' : '뉴스 새로고침'}</button>}
      </div>
      {error && <p className="error small" role="alert">뉴스를 불러오지 못했습니다.{!!data?.news.length && ' 이전 기사를 표시합니다.'}</p>}
      {data?.stale && <p className="research-late small">갱신이 늦어져 {researchTime(data.updated_at)}에 받은 기사를 표시합니다.</p>}
      {controls}
      {data && (data.news.length === 0 ? (
        <p className="muted small">{unavailable ? '뉴스 제공처에 연결하지 못했습니다.' : '최근 공개된 기사가 없습니다.'}</p>
      ) : (
        <ul className="research-news-list">
          {data.news.map(n => {
            const href = safeHttpUrl(n.link)
            return (
              <li key={n.link || n.publisher + '|' + n.title}>
                {href ? <a href={href} target="_blank" rel="noopener noreferrer">{n.title}</a> : <span>{n.title}</span>}
                <div className="event-byline">
                  <small className="muted">{n.publisher} · {researchTime(n.published_at)}</small>
                  {action?.(n)}
                </div>
              </li>
            )
          })}
        </ul>
      ))}
      {data && data.source !== 'mock' && data.news.some(n => !n.link) && (
        <small className="research-origin">원문이 무료인지 확인할 수 없으면 제목만 표시합니다.</small>
      )}
    </section>
  )
}

export function MarketNews({ market }: { market: Market }) {
  const load = useCallback((signal: AbortSignal) => marketApi.news(market, null, signal), [market])
  const reading = useMarketResource(market, load)
  useNewsRefresh(reading, !!reading.data?.stale || reading.data?.source === 'unavailable')
  const { data, loading, error, reload } = reading
  return <NewsPanel data={data} loading={loading} error={error} reload={reload} heading={market === 'KR' ? '국내 시장 주요 뉴스' : '미국 시장 주요 뉴스'} />
}

export function useStockResearch(market: Market, symbol: string) {
  const key = symbol ? `${market}:${symbol}` : null
  const loadNews = useCallback((signal: AbortSignal) => marketApi.news(market, symbol, signal), [market, symbol])
  const load = useCallback((signal: AbortSignal) => marketApi.research(market, symbol, signal), [market, symbol])
  const news = useMarketResource(key, loadNews)
  useNewsRefresh(news, !!news.data?.stale || news.data?.source === 'unavailable')
  const details = useMarketResource(key, load)
  const { data } = details
  // The combined response also carries headlines, including on older servers.
  const feed = news.data ?? (data?.news.length ? {
    market, symbol, source: data.sources?.news ?? data.source, news: data.news,
    updated_at: data.news_updated_at ?? data.updated_at, stale: !!data.news_stale,
  } : null)
  return {
    ...details,
    news: { data: feed, loading: news.loading, error: news.error, reload: news.reload },
    reload: () => { details.reload(); news.reload() },
  }
}

export default function Research({ market, symbol }: { market: Market; symbol: string }) {
  const { data, error, loading, reload, news } = useStockResearch(market, symbol)
  return (
    <div className="research-hub">
      <div className="research-card-head">
        <span className="muted small">
          {data && `${data.source === 'mock' ? '모의 자료 · ' : ''}${researchTime(data.updated_at)} 조회 (한국)`}
          {!data && loading && '리서치 자료를 불러오는 중…'}
        </span>
        <button type="button" className="small" disabled={loading} title="제공처별로 저장된 최신 자료를 다시 확인합니다." onClick={reload}>
          {loading ? '조회 중' : '새로고침'}
        </button>
      </div>
      {error && <p role="alert" className="error small">{error}{data && ' 이전 자료를 표시합니다.'}</p>}
      <NewsPanel {...news} />
      {(!news.loading || news.data) && !news.data?.news.length && <MarketNews market={market} />}
      {data && <>
        <MacroPanel snapshot={data.macro} />
        <FundamentalsPanel data={data} />
        <small className="muted">저장된 일봉 {data.cache.cached_bars_1d.toLocaleString('ko-KR')}개{data.cache.latest_date && ` · 최근 ${data.cache.latest_date}`}</small>
      </>}
    </div>
  )
}
