import type { Instrument, Market, WatchItem, WatchQuote } from '../api/types'

export const deskSections = [
  { id: 'summary', name: '종목 요약', keywords: '주가 뉴스 차트 실적 배당' },
  { id: 'briefing', name: '관심 뉴스', keywords: '일정 실적 캘린더 헤드라인 공시 모아보기 기사 전후 주가 DART SEC' },
  { id: 'disclosures', name: '공시·재무', keywords: '전자공시 dart sec 보고서 연간 재무제표' },
  { id: 'screen', name: '조건 검색', keywords: '검색 스크리너 관심종목 필터 거래량 이동평균 낙폭 탐색 csv' },
  { id: 'compare', name: '종목 비교', keywords: '수익률 변동성 상관관계 낙폭' },
  { id: 'tools', name: '계산·알림', keywords: '손실 수량 손절 익절 목표가 위험 손익분기 가격 알림 포지션' },
  { id: 'macro', name: '금리·경제', keywords: '거시 미국 국채 장단기 vix 달러 환율 물가 고용 실업률 근원 cpi bls 경제지표' },
] as const
export type DeskSection = typeof deskSections[number]['id']

export function deskSection(value: string | null): DeskSection {
  return deskSections.find(s => s.id === value)?.id ?? 'summary'
}

export function deskPath(section: DeskSection) {
  return section === 'summary' ? '/desk' : `/desk?view=${section}`
}

export function validSymbol(market: Market, symbol: string): boolean {
  if (market === 'KR') return /^[A-Z0-9]{6}$/.test(symbol)
  return /^[A-Z][A-Z0-9.\-]{0,11}$/.test(symbol) && !symbol.includes('..')
}

export function stockKey(stock: Pick<WatchItem, 'market' | 'symbol'>) {
  return `${stock.market}:${stock.symbol}`
}

export type ListGroup = 'all' | 'watch' | 'real' | 'virtual'
export interface DeskItem extends WatchItem {
  watch: boolean
  real: boolean
  virtual: boolean
}

export function mergeUniverse(market: Market, watch: WatchItem[], bots: { real: WatchItem[]; virtual: WatchItem[] }): DeskItem[] {
  const seen = new Map<string, DeskItem>()
  function add(item: WatchItem, field: Exclude<ListGroup, 'all'>) {
    if (item.market !== market) return
    const symbol = item.symbol.trim().toUpperCase()
    if (!symbol) return
    const row = seen.get(symbol) ?? { market, symbol, name: item.name?.trim() || symbol, watch: false, real: false, virtual: false }
    row[field] = true
    if (row.name === row.symbol && item.name) row.name = item.name
    seen.set(symbol, row)
  }
  for (const w of watch) add(w, 'watch')
  for (const b of bots.real) add(b, 'real')
  for (const b of bots.virtual) add(b, 'virtual')
  return Array.from(seen.values())
}

export function priceOf(q?: WatchQuote) {
  if (q?.error || q?.price == null || !Number.isFinite(q.price) || q.price <= 0) return null
  return q.price
}

/** The broker may fall back to price=previous when no previous close was available. */
export function changeOf(q?: WatchQuote) {
  const price = priceOf(q)
  if (price === null || q?.prev_close == null || !Number.isFinite(q.prev_close) || q.prev_close <= 0) return null
  const value = (price / q.prev_close - 1) * 100
  return Number.isFinite(value) ? Number(value.toFixed(2)) : null
}

export type Move = 'up' | 'down' | 'flat' | 'unknown'
export function direction(value: number | null): Move {
  if (value === null || !Number.isFinite(value)) return 'unknown'
  return value > 0 ? 'up' : value < 0 ? 'down' : 'flat'
}

export function signed(value: number | null, suffix = '%', digits = 2) {
  if (value === null || !Number.isFinite(value)) return '—'
  const normalized = Number(value.toFixed(digits))
  return `${normalized > 0 ? '+' : ''}${normalized.toFixed(digits)}${suffix}`
}

export function quoteTime(ms?: number | null) {
  if (!ms || !Number.isFinite(ms)) return '수신 대기'
  return new Date(ms).toLocaleTimeString('ko-KR', {
    timeZone: 'Asia/Seoul', hourCycle: 'h23', hour: '2-digit', minute: '2-digit', second: '2-digit',
  })
}

const reportedClock = new Intl.DateTimeFormat('ko-KR', {
  timeZone: 'Asia/Seoul', year: 'numeric', month: '2-digit', day: '2-digit',
  hourCycle: 'h23', hour: '2-digit', minute: '2-digit', second: '2-digit',
})

export function reportedTime(quote?: WatchQuote | null) {
  const seconds = quote?.reported_time
  if (quote?.provider === 'mock' || !seconds || !Number.isSafeInteger(seconds) || seconds <= 0 || seconds >= 1e11) return null
  return reportedClock.format(seconds * 1000)
}

export interface DeskRow {
  stock: DeskItem
  price: number | null
  move: Move
  change: number | null
  error: boolean
  stale: boolean
  inBatch: boolean
}

export function delayedSource(q: WatchQuote | null | undefined, now: number, marketOpen: boolean) {
  if (!q?.reported_time || q.provider === 'mock') return false
  const age = now - q.reported_time * 1000
  return age < -60_000 || (marketOpen && age > 300_000)
}

export function staleQuote(q: WatchQuote | undefined, now: number, ttl: number, marketOpen: boolean, failed: boolean) {
  return priceOf(q) !== null && (failed || !q?.receivedAt || now - q.receivedAt > ttl
    || q.receivedAt > now + 3000 || delayedSource(q, now, marketOpen))
}

export function deskRows(stocks: DeskItem[], quotes: Record<string, WatchQuote>, now: number, ttl: number,
  marketOpen = false, failed = false): DeskRow[] {
  return stocks.map((stock, i) => {
    const q = quotes[stock.symbol]
    const price = priceOf(q)
    const stale = staleQuote(q, now, ttl, marketOpen, failed)
    const change = stale ? null : changeOf(q)
    return {
      stock: stock.name === stock.symbol && q?.name ? { ...stock, name: q.name } : stock,
      price, move: direction(change), change, error: !!q?.error, stale, inBatch: i < AUTO_QUOTE_LIMIT,
    }
  })
}

// Kept in sync with the market provider's bounded request list.
export const AUTO_QUOTE_LIMIT = 40
export type DeskSort = 'default' | 'gainers' | 'losers' | 'swing' | 'name'
export function sortRows(rows: DeskRow[], sort: DeskSort) {
  if (sort === 'default') return rows
  return [...rows].sort((a, b) => {
    if (sort === 'name') return a.stock.name.localeCompare(b.stock.name, 'ko')
    if (a.change === null || b.change === null) return Number(a.change === null) - Number(b.change === null)
    if (sort === 'swing') return Math.abs(b.change) - Math.abs(a.change)
    return sort === 'gainers' ? b.change - a.change : a.change - b.change
  })
}

export function breadth(rows: DeskRow[]) {
  const counts = { up: 0, down: 0, flat: 0, unknown: 0 }
  let total = 0
  for (const row of rows) {
    counts[row.move]++
    if (row.change !== null) total += row.change
  }
  const count = rows.length - counts.unknown
  return { ...counts, count, mean: count ? total / count : null }
}

export function findStocks({ query, market, local, remote }: {
  query: string
  market: Market
  local: WatchItem[]
  remote: Instrument[]
}): WatchItem[] {
  const term = query.trim().toUpperCase()
  const rows = new Map<string, WatchItem>()
  function include(item: WatchItem) {
    const symbol = item.symbol.trim().toUpperCase()
    if (item.market !== market || rows.has(symbol) || !validSymbol(market, symbol)) return
    rows.set(symbol, { market, symbol, name: item.name?.trim() || symbol })
  }
  for (const stock of local) {
    if (!term || `${stock.symbol} ${stock.name}`.toUpperCase().includes(term)) include(stock)
  }
  for (const stock of remote) include(stock)
  return Array.from(rows.values()).sort((a,b) => Number(b.symbol === term) - Number(a.symbol === term)).slice(0,10)
}
