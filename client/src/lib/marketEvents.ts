import type { Feed, Filing } from '../api/official'
import type { Candle, Market, WatchItem } from '../api/types'
import { analyzeDaily, dailyBars, dateLabel } from './deskAnalytics'
import { exchangeDay, tradeMillis } from './marketStream'
import { sourceProblems } from './official'

export function newsDay(market: Market, timestamp?: string | null) {
  const ms = tradeMillis(timestamp)
  return ms != null ? exchangeDay(market, ms) : null
}

export function sameEnvironment(source: string, provider: string) {
  if (source === 'mock') return provider === 'mock'
  return ['toss', 'kiwoom'].includes(provider) && ['sec', 'dart', 'yahoo', 'yahoo_rss', 'google_news', 'naver', 'naver+yahoo'].includes(source)
}

export function newsDates(market: Market, items: { published_at: string | null }[]) {
  const counts = new Map<string, number>()
  for (const item of items) {
    const day = newsDay(market, item.published_at)
    if (day) counts.set(day, (counts.get(day) ?? 0) + 1)
  }
  return Array.from(counts, ([day, count]) => ({ day, count })).sort((a, b) => b.day.localeCompare(a.day))
}

export interface NewsTimeline {
  days: ReturnType<typeof newsDates>
  selected: string | null
  source: string
}

export function newsMarkers(times: number[], provider?: string, news?: NewsTimeline) {
  if (!times.length || !provider || !news || !sameEnvironment(news.source, provider)) return null
  const included = new Map<number, string[]>()
  let marker: number | undefined
  for (const { day } of news.days) {
    const target = Date.parse(day) / 1000
    if (!Number.isFinite(target) || target < times[0]) continue
    const index = times.findIndex(t => t >= target)
    if (index < 0) continue
    included.set(index, [...(included.get(index) ?? []), day])
    if (day === news.selected) marker = index
  }
  const indices = [...included.keys()].sort((a, b) => a - b)
  function nextDay(index: number) {
    const days = included.get(index)
    if (!days) return null
    return days[days.indexOf(news?.selected ?? '') + 1] ?? null
  }
  return { indices, marker, nextDay }
}

interface FilingRow {
  key: string
  stock: WatchItem
  filing: Filing
  stale: boolean
  source: string
  received: string
}
interface CompanyFeed {
  stock: WatchItem
  feed: (Feed<Filing[]> & { searchUrl?: string | null }) | null
}

export function filingDigest(records: CompanyFeed[]) {
  const seen = new Map<string, FilingRow>()
  const missing: { stock: WatchItem; issue: string; url?: string | null }[] = []
  const empty: string[] = []
  for (const { stock, feed } of records) {
    if (!feed || feed.data == null) {
      missing.push({ stock, issue: feed ? sourceProblems[feed.status] : '공시 조회 실패', url: feed?.searchUrl })
      continue
    }
    if (!feed.data.length) empty.push(stock.symbol)
    for (const filing of feed.data) {
      const key = JSON.stringify([stock.market, stock.symbol, filing.filed, filing.kind, filing.title,
        filing.details, filing.amended, filing.url])
      seen.set(key, { key, stock, filing, stale: feed.status === 'stale', source: feed.source, received: feed.received_at })
    }
  }
  const items = [...seen.values()].sort((a, b) => b.filing.filed.localeCompare(a.filing.filed)
    || a.stock.symbol.localeCompare(b.stock.symbol))
  return { items, missing, empty }
}

export function findDisclosures(rows: FilingRow[], query: string, amended: boolean) {
  const terms = query.toLowerCase().trim().split(/\s+/)
  return rows.filter(({ stock, filing: f }) => {
    if (amended && !f.amended) return false
    const text = [stock.name, stock.symbol, f.title, f.kind, f.filed, f.details].join(' ').toLowerCase()
    return terms.every(t => text.includes(t))
  })
}

/** Date alignment only. Neither filing nor news dates imply the time the market learned the information. */
export function eventPrices(symbol: string, input: Candle[], filed: string) {
  if (!/^\d{4}-\d\d-\d\d$/.test(filed)) return null
  const target = Date.parse(filed) / 1000
  if (!Number.isFinite(target) || dateLabel(target) !== filed) return null
  const bars = dailyBars(input)
  const anchor = bars.findIndex(b => b.time >= target)
  if (anchor < 1) return null
  const first = Math.max(0, anchor - 5)
  const window = bars.slice(first, anchor + 6)
  const result = analyzeDaily([{ symbol, bars: window }], window.length - 1)
  const base = bars[anchor - 1].close
  const change = (price: number) => (price / base - 1) * 100
  result.lines[0].returns = result.lines[0].prices.map(change)
  const points = [-1, 0, 1, 5].map(offset => {
    const b = bars[anchor + offset]
    return { offset, day: b ? dateLabel(b.time) : null, price: b?.close ?? null, change: b ? change(b.close) : null }
  })
  return { day: dateLabel(bars[anchor].time), index: anchor - first, points, result }
}
