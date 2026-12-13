import { useMemo, useState } from 'react'
import type { Market, WatchItem } from '../../api/types'
import { useDailyBars } from '../../hooks/useDailyBars'
import { analyzeDaily, dateLabel, periods } from '../../lib/deskAnalytics'
import { downloadCsv } from '../../lib/csv'
import { direction, quoteTime, signed, validSymbol } from '../../lib/marketDesk'
import { sourceName } from '../../lib/researchHub'
import {
  buildScreen, filterScreen, MAX_SCREEN, noFilters, parseFilters, screenCsv, sortScreen,
  type FilterInput, type ScreenRow, type SortBy, type SortOrder, type Trend,
} from '../../lib/stockScreen'
import { priceFormatter } from '../chart/format'
import ComparisonStats from './ComparisonStats'
import TrendChart from './TrendChart'
import './screen.css'

const trends: { key: Trend; label: string }[] = [
  { key: 'any', label: '제한 없음' }, { key: 'above20', label: '20일선 이상' },
  { key: 'below20', label: '20일선 미만' }, { key: 'both', label: '20·60일선 이상' },
]

const measures = [
  { key: 'close', name: '종가', help: '마지막 일봉의 종가입니다. 장중에는 계속 바뀔 수 있습니다.' },
  { key: 'change', name: '수익률', help: '시작일 종가 대비 마지막 종가의 변화율입니다.' },
  { key: 'drawdown', name: '최대 낙폭', help: '선택한 기간의 종가가 앞선 고점에서 가장 크게 떨어진 비율입니다.' },
  { key: 'volume', name: '거래량 배수', help: '마지막 거래량을 직전 20일 평균 거래량으로 나눈 값입니다.' },
  { key: 'ma20', name: '20일선 대비', help: '마지막 종가와 최근 20개 종가 평균의 차이입니다.' },
  { key: 'ma60', name: '60일선 대비', help: '마지막 종가와 최근 60개 종가 평균의 차이입니다.' },
  { key: 'rsi', name: 'RSI', help: '최근 14일의 상대적인 상승·하락 강도를 0~100으로 표시합니다.' },
  { key: 'volatility', name: '연 변동성', help: '일간 수익률이 20개 이상일 때 연 252거래일로 환산한 변동성입니다.' },
  { key: 'highGap', name: '고점 대비', help: '최근 252개 일봉의 최고가와 마지막 종가의 차이입니다.' },
] as const

function cell(row: ScreenRow, key: typeof measures[number]['key'], market: Market) {
  const value = row[key]
  if (value === null) return '—'
  if (key === 'close') return priceFormatter(market)(value)
  if (key === 'volume') return value.toFixed(2) + '배'
  if (key === 'rsi') return value.toFixed(1)
  if (key === 'volatility') return value.toFixed(2) + '%'
  return <span className={direction(value)}>{signed(value)}</span>
}

function Filters({ value, onChange }: { value: FilterInput; onChange: (f: FilterInput) => void }) {
  const input = (key: 'minReturn' | 'minVolume' | 'maxDrawdown', title: string, unit: string) => (
    <label>
      <span>{title}</span>
      <span className="screen-field">
        <input type="text" maxLength={12} inputMode={key === 'minReturn' ? 'text' : 'decimal'}
          placeholder="제한 없음" value={value[key]} onChange={e => onChange({ ...value, [key]: e.target.value })} />
        <small>{unit}</small>
      </span>
    </label>
  )
  return (
    <div className="screen-filters">
      {input('minReturn', '최소 수익률', '%')}
      {input('minVolume', '최소 거래량 배수', '배')}
      {input('maxDrawdown', '허용할 최대 하락폭', '%')}
      <label><span>종가 위치</span>
        <select value={value.trend} onChange={e => {
          const item = trends.find(t => t.key === e.target.value)
          if (item) onChange({ ...value, trend: item.key })
        }}>
          {trends.map(t => <option key={t.key} value={t.key}>{t.label}</option>)}
        </select>
      </label>
    </div>
  )
}

function Results({ rows, names, market, period, openStock }: {
  rows: ScreenRow[]
  names: Map<string, string>
  market: Market
  period: number
  openStock: (item: WatchItem) => void
}) {
  const [sort, setSort] = useState<SortBy>('change')
  const [order, setOrder] = useState<SortOrder>('desc')
  const [checked, setChecked] = useState<string[]>([])
  const items = sortScreen(rows, sort, order)
  const chosen = checked.flatMap(symbol => rows.filter(r => r.symbol === symbol))
  const result = useMemo(() => analyzeDaily(checked.flatMap(symbol => rows.filter(r => r.symbol === symbol)), period),
    [checked, rows, period])
  const columns = [{ key: 'symbol', name: '종목 코드', help: '종목 코드 순서입니다.' } as const, ...measures]
  const sortHeading = (k: SortBy) => {
    if (sort === k) setOrder(order === 'asc' ? 'desc' : 'asc')
    else { setSort(k); setOrder(k === 'symbol' ? 'asc' : 'desc') }
  }
  const exportScreen = () => {
    if (items.length) downloadCsv(`mightytrade-${market}-screen-${dateLabel(items[0].to)}.csv`, screenCsv(market, items, names))
  }
  return <>
    <section className="desk-card screen-results">
      <div className="desk-card-head">
        <h3>조건에 맞는 종목 <small>{items.length}개</small></h3>
        <button type="button" onClick={exportScreen} disabled={!items.length} title="현재 조건과 정렬을 적용한 표만 이 기기에 저장합니다.">결과 CSV 저장</button>
      </div>
      {items.length === 0 ? <p className="desk-empty">조건에 맞는 종목이 없습니다. 조건을 줄이거나 기간을 바꿔 보세요.</p> : <>
        <div className="screen-controls">
          <span>종목명은 요약 보기 · 체크하면 여기서 비교 ({chosen.length}/5)</span>
          {!!checked.length && <button type="button" onClick={() => setChecked([])}>비교 해제</button>}
          <div className="screen-mobile-sort">
            <select value={sort} aria-label="정렬 항목" onChange={e => {
              const column = columns.find(c => c.key === e.target.value)
              if (column) sortHeading(column.key)
            }}>
              {columns.map(c => <option key={c.key} value={c.key}>{c.name}</option>)}
            </select>
            <button type="button" onClick={() => sortHeading(sort)}>{order === 'desc' ? '내림차순 ↓' : '오름차순 ↑'}</button>
          </div>
        </div>
        <div className="desk-scroll" role="region" aria-label="조건 검색 결과" tabIndex={0}>
          <table>
            <thead><tr>{columns.map(c => (
              <th scope="col" key={c.key} aria-sort={sort === c.key ? (order === 'desc' ? 'descending' : 'ascending') : 'none'}>
                <button type="button" title={c.help} onClick={() => sortHeading(c.key)}>
                  {c.name}{sort === c.key ? order === 'desc' ? ' ↓' : ' ↑' : ''}
                </button>
              </th>
            ))}</tr></thead>
            <tbody>{items.map(row => {
              const name = names.get(row.symbol) ?? row.symbol
              const selected = checked.includes(row.symbol)
              return <tr key={row.symbol} className={selected ? 'is-selected' : ''}>
                <th scope="row">
                  <div>
                    <input type="checkbox" aria-label={`${name} 수익률 비교`} checked={selected}
                      disabled={!selected && chosen.length >= 5} onChange={() => setChecked(selected
                        ? checked.filter(s => s !== row.symbol) : [...chosen.map(r => r.symbol), row.symbol])} />
                    <button type="button" title={`${name} 종목 요약`} onClick={() => openStock({ market, symbol: row.symbol, name })}>
                      <b>{name}</b><small>{row.symbol}</small>
                    </button>
                  </div>
                </th>
                {measures.map(m => <td key={m.key} title={m.help} data-title={m.name}>{cell(row, m.key, market)}</td>)}
              </tr>
            })}</tbody>
          </table>
        </div>
        <p className="desk-note">종가는 {market === 'KR' ? '원' : '달러'} 단위입니다. 거래량은 직전 20일 평균과 비교합니다. 고점은 최근 252일 기준이고 자료가 부족한 칸은 —로 표시합니다. 주가 변동만 계산하며 배당과 거래비용은 따로 반영하지 않습니다.</p>
      </>}
    </section>
    {chosen.length >= 2 && result.lines.length > 1 && <>
      <section className="desk-card desk-price-chart">
        <div className="desk-card-head"><h3>선택한 종목 수익률 <small>{period}거래일</small></h3></div>
        <TrendChart result={result} market={market} mode="returns" />
      </section>
      <ComparisonStats result={result} />
    </>}
  </>
}

export default function StockScreen({ market, options, openStock }: {
  market: Market
  options: WatchItem[]
  openStock: (item: WatchItem) => void
}) {
  const [selection, setSelection] = useState<string[] | null>(null)
  const [request, setRequest] = useState<WatchItem[]>([])
  const [period, setPeriod] = useState<number>(21)
  const [filters, setFilters] = useState<FilterInput>(noFilters)
  const available = options.filter(s => s.market === market && validSymbol(market, s.symbol))
  const picks = selection === null ? available.slice(0, MAX_SCREEN) : available.filter(s => selection.includes(s.symbol))
  const symbols = picks.map(s => s.symbol)
  const requested = request.map(s => s.symbol)
  const { data, error, loading, reload } = useDailyBars(market, requested)
  const current = requested.join(',') === symbols.join(',')
  const screen = useMemo(() => buildScreen(data ?? [], period), [data, period])
  const names = useMemo(() => new Map(request.map(s => [s.symbol, s.name])), [request])
  const parsed = parseFilters(filters)
  const filtered = parsed ? filterScreen(screen.rows, parsed) : []
  const query = () => {
    if (!picks.length || loading) return
    if (current) reload()
    else setRequest(picks)
  }
  const change = (symbol: string) => {
    if (symbols.includes(symbol)) setSelection(symbols.filter(s => s !== symbol))
    else if (symbols.length < MAX_SCREEN) setSelection([...symbols, symbol])
  }
  return <>
    <section className="desk-card screen-search">
      <div className="desk-card-head">
        <h3>내 종목 조건 검색 <small>{symbols.length}/{MAX_SCREEN}</small></h3>
        <button type="button" onClick={() => setSelection(selection?.length === 0 ? null : [])}>
          {selection?.length === 0 ? '앞에서 선택' : '선택 해제'}
        </button>
        <button type="button" className="desk-primary" disabled={!picks.length || loading} onClick={query}>
          {loading ? '일봉 조회 중…' : `${symbols.length}종목 ${current && request.length ? '다시 조회' : '조회'}`}
        </button>
      </div>
      <div className="brief-options" role="group" aria-label="조건을 확인할 종목">
        {available.map(s => <button type="button" key={s.symbol} title={s.symbol} aria-pressed={symbols.includes(s.symbol)}
          disabled={!symbols.includes(s.symbol) && symbols.length === MAX_SCREEN} onClick={() => change(s.symbol)}>{s.name}</button>)}
      </div>
      <p className="desk-note">현재 종목과 관심·봇 목록에서 최대 {MAX_SCREEN}개를 고르세요. 최근 2분 안에 확인한 일봉은 다시 사용합니다. 같은 종목을 다시 조회하면 새로 요청합니다.</p>
      {loading && <p role="status" className="desk-note">가격을 두 종목씩 확인하고 있습니다.</p>}
      {error && <p className="desk-warning" role="alert">{error}</p>}
      {!current && !!request.length && <p className="desk-warning">종목 선택이 바뀌었습니다. 조회를 눌러 새 결과를 확인하세요.</p>}
    </section>
    <section className="desk-card">
      <div className="desk-card-head">
        <h3>기간과 조건</h3>
        <div className="desk-segments" role="group" aria-label="검색 기간">
          {periods.map(n => <button type="button" key={n} onClick={() => setPeriod(n)} aria-pressed={period === n}>{n}일</button>)}
        </div>
        <button type="button" onClick={() => setFilters(noFilters)}>조건 지우기</button>
      </div>
      <Filters value={filters} onChange={setFilters} />
      {!parsed ? <p className="desk-warning" role="alert">소수 둘째 자리까지 입력하세요. 수익률은 -100% 이상, 하락폭은 0~100%, 거래량은 0배 이상입니다.</p>
        : <p className="desk-note">비워 둔 조건은 무시합니다. 최대 하락폭에 10을 넣으면 기간 중 고점에서 10% 이내로 하락한 종목만 남습니다. 숫자 조건은 표시한 소수 둘째 자리까지 비교합니다.</p>}
      {data && current && !loading && <>
        {screen.from != null && screen.to != null && <div className="screen-stamp">
          <b>{dateLabel(screen.from)} ~ {dateLabel(screen.to)}</b>
          <span>{sourceName(screen.provider)} · 가장 이른 조회 {quoteTime(Math.min(...screen.rows.map(r => r.at)))} (한국)</span>
        </div>}
        {screen.excluded.length > 0 && <p className="desk-warning" role="status">비교 제외 · {screen.excluded.map(r => `${r.symbol} (${r.reason})`).join(' · ')}</p>}
        <p className="desk-note">장중 일봉은 변할 수 있습니다. 마지막 날짜가 가장 최근이고 거래일 구성이 같은 종목 중 가장 큰 그룹을 비교합니다. 같은 수이면 목록에서 먼저 나온 그룹을 씁니다.</p>
      </>}
    </section>
    {data && current && !loading && !error && parsed && screen.rows.length > 0 &&
      <Results rows={filtered} names={names} market={market} period={period} openStock={openStock} />}
  </>
}
