import { useMemo, useState } from 'react'
import type { Candle, Market, WatchItem } from '../../api/types'
import { downloadCsv } from '../../lib/csv'
import { comparisonCsv } from '../../lib/stockScreen'
import { useDailyBars } from '../../hooks/useDailyBars'
import { useSymbolSearch } from '../../hooks/useSymbolSearch'
import { analyzeDaily, dateLabel, MIN_DAILY_SAMPLES, periods, priceSignals } from '../../lib/deskAnalytics'
import { direction, quoteTime, signed, validSymbol, type DeskItem } from '../../lib/marketDesk'
import { newsMarkers, type NewsTimeline } from '../../lib/marketEvents'
import { sourceName } from '../../lib/researchHub'
import { priceFormatter } from '../chart/format'
import ComparisonStats from './ComparisonStats'
import TrendChart, { palette, type ChartMode } from './TrendChart'

function PriceSignals({ bars, market }: { bars: Candle[]; market: Market }) {
  const values = useMemo(() => priceSignals(bars), [bars])
  const fmt = priceFormatter(market)
  const rows = [
    { label: '20일선 대비', value: signed(values.ma20Gap), tone: direction(values.ma20Gap), tip: '최근 종가가 20일 평균보다 얼마나 높거나 낮은지 보여줍니다.' },
    { label: '60일선 대비', value: signed(values.ma60Gap), tone: direction(values.ma60Gap), tip: '최근 종가와 60일 평균의 차이입니다.' },
    { label: '252일 고점 대비', value: signed(values.distanceHigh), tip: '최근 일봉 252개에서 가장 높았던 가격과 최근 종가의 차이입니다.' },
    { label: '거래량 배수', value: values.relativeVolume != null ? values.relativeVolume.toFixed(2) + '배' : '—', tip: '최근 거래량을 직전 20일 평균으로 나눈 값입니다. 장중에는 하루치 거래가 끝나지 않았습니다.' },
    { label: 'RSI (14일)', value: values.rsi?.toFixed(1) ?? '—', tip: '최근 상승과 하락의 상대적 강도를 0~100으로 나타냅니다.' },
    { label: '평균 변동폭', value: values.atr != null ? fmt(values.atr) + (market === 'KR' ? '원' : '달러') : '—', tip: '전일 종가와 당일 고가·저가의 차이를 포함한 14일 평균 변동폭(ATR)입니다.' },
  ]
  return <div className="desk-signals">
    {rows.map(row => <div key={row.label} title={row.tip}>
      <span>{row.label}</span>
      <b className={row.tone}>{row.value}</b>
    </div>)}
  </div>
}

function PeerPicker({ stock, peers, change, options }: {
  stock: WatchItem
  peers: WatchItem[]
  change: (items: WatchItem[]) => void
  options: DeskItem[]
}) {
  const [query, setQuery] = useState('')
  const { stocks, searching, error } = useSymbolSearch(stock.market, query, options)
  const chosen = [stock, ...peers]
  const matches = stocks.filter(s => !chosen.some(c => c.symbol === s.symbol))
  const term = query.trim().toUpperCase()
  const direct = !searching && validSymbol(stock.market, term) && !chosen.concat(matches).some(s => s.symbol === term)
  const add = (item: WatchItem) => {
    if (chosen.length >= 5 || chosen.some(s => s.symbol === item.symbol)) return
    change([...peers, item])
    setQuery('')
  }
  return (
    <div className="peer-picker">
      <div className="peer-current">
        <b style={{ color: palette[0] }}>{stock.symbol} 기준</b>
        {peers.map((peer, i) => (
          <button type="button" key={peer.symbol} style={{ color: palette[i + 1] }}
            title={peer.name} aria-label={`${peer.symbol} 비교에서 빼기`}
            onClick={() => change(peers.filter(p => p.symbol !== peer.symbol))}>{peer.symbol} ×</button>
        ))}
      </div>
      {peers.length < 4 && <div className="peer-search">
        <input type="search" aria-label="비교할 종목 검색" value={query}
          onChange={e => setQuery(e.target.value)} maxLength={60} placeholder="같은 시장에서 최대 4개 추가" />
        {matches.slice(0, 5).map(s => <button type="button" key={s.symbol} title={s.symbol} onClick={() => add(s)}>＋ {s.name}</button>)}
        {direct && <button type="button" onClick={() => add({ market: stock.market, symbol: term, name: term })}>＋ {term} 코드로 추가</button>}
        {searching && <span role="status">검색 중…</span>}
        {error && <span className="desk-warning">{error}</span>}
        {term && !matches.length && !direct && !searching && !error && <span>추가할 수 있는 종목이 없습니다.</span>}
      </div>}
    </div>
  )
}

export default function PriceHistory({ stock, compare = false, options = [], news }: {
  stock: WatchItem
  compare?: boolean
  options?: DeskItem[]
  news?: NewsTimeline & { change: (day: string | null) => void }
}) {
  const [peers, setPeers] = useState<WatchItem[]>([])
  const [period, setPeriod] = useState<number>(63)
  const [mode, setMode] = useState<ChartMode>(compare ? 'returns' : 'prices')
  const { data, loading, error, reload } = useDailyBars(stock.market, [stock, ...peers].map(s => s.symbol))
  const reading = data?.[0]?.data
  const provider = reading?.provider
  const mixed = data?.some(r => r.data && r.data.provider !== provider)
  const result = useMemo(() => analyzeDaily(data?.map(r => ({
    symbol: r.symbol, bars: r.data?.candles ?? [],
  })) ?? [], period), [data, period])
  const { times, samples, skipped, lines } = result
  const marks = newsMarkers(times, provider, news)
  const first = lines[0]
  const hasData = !mixed && first !== undefined
  const modes: { key: ChartMode; name: string }[] = [
    { key: 'prices', name: '종가' }, { key: 'returns', name: '수익률' }, { key: 'drawdowns', name: '낙폭' },
  ]
  const total = first?.returns.at(-1) ?? null
  const currency = stock.market === 'KR' ? '원' : '달러'

  return (
    <>
      <section className="desk-card desk-price-chart" aria-busy={loading}>
        <div className="desk-card-head">
          <h3>{compare ? '종목 비교' : '가격 흐름'} <small>일봉 · {currency}</small></h3>
          {compare && hasData && provider && <button type="button" disabled={loading || !!error || data?.some(r => !!r.error)}
            onClick={() => downloadCsv(`mightytrade-${stock.market}-compare-${dateLabel(times.at(-1)!)}.csv`, comparisonCsv(stock.market, result, provider))}
            title="비교 차트에 표시한 공통 날짜별 종가·누적 수익률·낙폭을 저장합니다.">비교 CSV 저장</button>}
          <button type="button" disabled={loading} onClick={reload}>{loading ? '일봉 조회 중…' : '일봉 새로고침'}</button>
        </div>
        {compare && <PeerPicker stock={stock} peers={peers} change={setPeers} options={options} />}
        <div className="desk-plot-options">
          <div className="desk-segments" role="group" aria-label="비교할 일봉 수">
            {periods.map(n => <button type="button" key={n} aria-pressed={period === n} onClick={() => setPeriod(n)}>{n}일</button>)}
          </div>
          <div className="desk-segments" role="group" aria-label="차트 값">
            {modes.filter(m => !compare || m.key !== 'prices').map(m => <button type="button" key={m.key}
              aria-pressed={mode === m.key} onClick={() => setMode(m.key)}>{m.name}</button>)}
          </div>
        </div>
        {error && <p className="desk-warning">{error}</p>}
        {data?.map(r => r.error && <p key={r.symbol} className="desk-warning">{r.symbol} · {r.error}{r.data && ` · ${quoteTime(r.data.updatedAt)} 저장값을 표시합니다.`}</p>)}
        {hasData && <>
          <div className="desk-plot-meta">
            <span>{dateLabel(times[0])} ~ {dateLabel(times.at(-1)!)} · {times.length - 1}일</span>
            <span>{stock.symbol} <b className={direction(total)}>{signed(total)}</b></span>
            <span>최대 낙폭 <b>{signed(first.mdd)}</b></span>
          </div>
          <TrendChart key={`${times[0]}:${times.at(-1)}:${lines.length}`} result={result}
            market={stock.market} mode={mode} marker={marks?.marker} news={marks?.indices}
            selectNews={marks && news ? i => news.change(marks.nextDay(i)) : undefined} />
          {news?.selected && <p role="status" className="desk-news-caption">
            {news.selected} 기사 · {!marks ? '자료 출처가 달라 표시를 생략했습니다.'
              : marks.marker == null ? '선택한 기간에 연결할 일봉이 없습니다.'
              : `${dateLabel(times[marks.marker])} 일봉 표시${dateLabel(times[marks.marker]) !== news.selected ? ' · 기사 날짜 이후 첫 일봉' : ''}`}
          </p>}
          {!news?.selected && !!marks?.indices.length && <p className="desk-news-caption">
            <span aria-hidden>●</span> 노란 점을 누르면 관련 기사를 봅니다. 발행일에 일봉이 없으면 그다음 일봉에 표시합니다.
          </p>}
          {reading && !compare && <PriceSignals market={stock.market} bars={reading.candles} />}
          {times.length <= period && <p className="desk-warning">자료가 부족해 확인된 {times.length}개 날짜만 표시합니다.</p>}
          {compare && <p className="desk-note">
            공통 날짜 {times.length}개 · 일간 수익률 {samples}개{skipped > 0 && ` · 일부 종목만 있는 ${skipped}개 날짜는 제외했습니다.`}
            {samples < MIN_DAILY_SAMPLES && ` · 변동성·상관계수·베타는 일간 수익률 ${MIN_DAILY_SAMPLES}개부터 계산합니다.`}
          </p>}
          <p className="desk-note">{sourceName(provider)} · {quoteTime(reading?.updatedAt)} 기준 종목 조회 · 장중 일봉은 달라질 수 있습니다. 배당과 거래비용은 별도 반영하지 않습니다.</p>
        </>}
        {mixed && <p className="desk-warning">시세 제공처가 달라 비교를 멈췄습니다. 일봉을 다시 조회하세요.</p>}
        {!hasData && !mixed && !loading && !error && !data?.some(r => r.error) && (
          <p className="desk-empty">모든 종목에 종가가 있는 날짜가 두 개 이상 필요합니다.</p>
        )}
        {loading && !hasData && <p className="desk-empty" role="status">일별 가격을 불러오고 있습니다.</p>}
      </section>
      {compare && hasData && <ComparisonStats result={result} />}
    </>
  )
}
