import { useState } from 'react'
import type { Market, WatchItem } from '../../api/types'
import { useMarketData } from '../../context/MarketDataContext'
import { AUTO_QUOTE_LIMIT, breadth, quoteTime, signed, sortRows, type DeskRow, type DeskSort, type ListGroup, type Move } from '../../lib/marketDesk'
import { priceFormatter } from '../chart/format'

const groups: { key: ListGroup; label: string }[] = [
  { key: 'all', label: '전체' }, { key: 'watch', label: '관심' },
  { key: 'real', label: '실제 봇' }, { key: 'virtual', label: '모의 봇' },
]
const sortOptions: { key: DeskSort; title: string }[] = [
  { key: 'default', title: '기본 순서' }, { key: 'gainers', title: '상승률 순' },
  { key: 'losers', title: '하락률 순' }, { key: 'swing', title: '변동폭 순' }, { key: 'name', title: '이름 순' },
]
const moves: { id: Move; label: string }[] = [
  { id: 'up', label: '상승' }, { id: 'flat', label: '보합' }, { id: 'down', label: '하락' }, { id: 'unknown', label: '미확인' },
]

function status(row: DeskRow) {
  if (row.stale) return '갱신 지연'
  if (row.error) return '조회 실패'
  if (row.price === null) return row.inBatch ? '수신 대기' : '선택해 조회'
  if (row.change === null) return '기준가 없음'
  return signed(row.change)
}

function heat(row: DeskRow) {
  if (row.change === null || row.change === 0) return undefined
  const alpha = 0.12 + Math.min(1, Math.abs(row.change) / 5) * 0.45
  return row.move === 'up' ? `rgba(206, 62, 70, ${alpha})` : `rgba(44, 99, 201, ${alpha})`
}

interface Props {
  market: Market
  rows: DeskRow[]
  selected: WatchItem | null
  onSelect: (stock: WatchItem) => void
  onSearch: () => void
  now: number
}

export default function MarketMonitor({ market, rows, selected, onSelect, onSearch, now }: Props) {
  const { refreshMs, cycleRefreshMs, refreshMarketQuotes, refreshingQuotesByMarket, quotesErrorByMarket,
    lastQuoteAtByMarket, watchlistError, quotesByMarket } = useMarketData()
  const [group, setGroup] = useState<ListGroup>('all')
  const [sort, setSort] = useState<DeskSort>('default')
  const [map, setMap] = useState(true)
  const [filter, setFilter] = useState<Move | null>(null)
  const [term, setTerm] = useState('')
  const relevant = group === 'all' ? rows : rows.filter(r => r.stock[group])
  const stats = breadth(relevant)
  const needle = term.trim().toLowerCase()
  const filtered = sortRows(relevant.filter(row => {
    return (!filter || row.move === filter) && (!needle || `${row.stock.name} ${row.stock.symbol}`.toLowerCase().includes(needle))
  }), sort)
  const fmt = priceFormatter(market)
  const last = lastQuoteAtByMarket[market]
  const pending = refreshingQuotesByMarket[market]
  const refresh = () => { void refreshMarketQuotes(market, true) }

  return (
    <aside className="desk-monitor" aria-label="관심종목과 봇 종목">
      <div className="monitor-head">
        <h2>내 종목 <small>{relevant.length}</small></h2>
        <div className="desk-segments" role="group" aria-label="종목 표시 방식">
          <button type="button" aria-pressed={map} onClick={() => setMap(true)}>지도</button>
          <button type="button" aria-pressed={!map} onClick={() => setMap(false)}>목록</button>
        </div>
      </div>
      <div className="monitor-groups" role="group" aria-label="종목 구분">
        {groups.map(({ key, label }) => <button type="button" key={key} aria-pressed={group === key}
          onClick={() => { setGroup(key); setFilter(null) }}>{label}</button>)}
      </div>
      <div className="monitor-summary">
        <div>
          <span title="선택한 그룹에서 확인할 수 있는 등락률을 같은 비중으로 평균했습니다.">목록 평균</span>
          <b className={stats.mean && stats.mean > 0 ? 'up' : stats.mean && stats.mean < 0 ? 'down' : ''}>{signed(stats.mean)}</b>
          <small>확인 {stats.count} / {relevant.length}</small>
        </div>
        <div className="breadth-bar" aria-hidden="true">
          {moves.map(({ id }) => stats[id] > 0 && <i key={id} className={id} style={{ flexGrow: stats[id] }} />)}
        </div>
        <div className="breadth-counts" role="group" aria-label="등락 조건으로 목록 좁히기">
          {moves.map(({ id, label }) => <button key={id} className={id} type="button" aria-pressed={filter === id}
            title={`${label} 종목만 봅니다. 다시 누르면 조건을 해제합니다.`}
            onClick={() => setFilter(filter === id ? null : id)}>{label} {stats[id]}</button>)}
        </div>
      </div>
      <div className="monitor-controls">
        <input type="search" maxLength={60} placeholder="목록에서 찾기" aria-label="내 종목 필터" value={term} onChange={e => setTerm(e.target.value)} />
        <select value={sort} aria-label="종목 정렬" onChange={e => setSort(sortOptions.find(o => o.key === e.target.value)?.key ?? 'default')}>
          {sortOptions.map(o => <option key={o.key} value={o.key}>{o.title}</option>)}
        </select>
      </div>
      <div className="monitor-freshness">
        <button type="button" onClick={cycleRefreshMs} title="누를 때마다 목록의 자동 조회 간격을 바꿉니다.">{refreshMs > 0 ? `${refreshMs / 1000}초마다` : '자동 꺼짐'}</button>
        <span title={last ? `마지막 목록 조회 후 ${Math.max(0, Math.floor((now - last) / 1000))}초 지났습니다.` : undefined}>{quoteTime(last)} {last ? '조회' : ''}</span>
        <button type="button" onClick={refresh} disabled={pending || !rows.length}>{pending ? '조회 중' : '새로고침'}</button>
      </div>
      {(watchlistError || quotesErrorByMarket[market]) && <p className="desk-warning" role="status">{watchlistError || quotesErrorByMarket[market]}</p>}
      <div className={map ? 'monitor-grid' : 'monitor-list'}>
        {filtered.map(row => {
          const { stock } = row
          const current = selected?.symbol === stock.symbol
          const quote = quotesByMarket[market][stock.symbol]
          return (
            <button key={stock.symbol} type="button" aria-pressed={current}
              style={map ? { backgroundColor: heat(row) } : undefined}
              title={`${stock.name} (${stock.symbol}) · ${status(row)} · ${quoteTime(quote?.receivedAt)}`}
              onClick={() => onSelect({ market, symbol: stock.symbol, name: stock.name })}>
              <span className="monitor-stock">
                <b>{stock.name}</b><small>{stock.symbol}{stock.real && ' · 실제'}{stock.virtual && ' · 모의'}</small>
              </span>
              <span className="monitor-price">{row.price !== null ? fmt(row.price) : '—'}</span>
              <span className={`monitor-change ${row.move}`}>{status(row)}</span>
            </button>
          )
        })}
      </div>
      {filtered.length === 0 && <div className="monitor-empty">
        <p>{rows.length ? '조건에 맞는 종목이 없습니다.' : '종목을 찾아 관심 목록을 만들어 보세요.'}</p>
        {rows.length > 0 && <button type="button" onClick={() => { setFilter(null); setGroup('all'); setTerm('') }}>조건 초기화</button>}
      </div>}
      {rows.length > AUTO_QUOTE_LIMIT && <p className="desk-note">기본 순서의 첫 {AUTO_QUOTE_LIMIT}종목과 선택 종목을 자동으로 조회합니다.</p>}
      <button type="button" className="monitor-search" onClick={onSearch}>＋ 다른 종목 찾기</button>
    </aside>
  )
}
