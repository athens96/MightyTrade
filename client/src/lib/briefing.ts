import type { WatchItem } from '../api/types'
import type { NewsFeed, StockResearch } from '../api/market'
import { loadInPairs } from './deskRequests'
import { safeHttpUrl } from './researchHub'

export interface BriefingRecord {
  stock: WatchItem
  marketDate?: string
  news: StockResearch['news']
  newsSource: string
  calendarSource: string
  earningsSource: string
  earningsDate: string | null
  dividendDate: string | null
  stale: boolean
}

export function briefingRecord(stock: WatchItem, data: StockResearch): BriefingRecord {
  if (data.market !== stock.market || data.symbol !== stock.symbol) throw new Error('다른 종목의 응답입니다.')
  return {
    stock,
    marketDate: data.market_date,
    news: data.news,
    newsSource: data.sources?.news ?? data.source,
    calendarSource: data.sources?.calendar ?? data.source,
    earningsSource: data.earnings.date_source ?? data.source,
    earningsDate: data.earnings.next_earnings_date,
    dividendDate: data.earnings.ex_dividend_date,
    stale: !!data.earnings.date_stale,
  }
}

interface Headline {
  key: string
  stocks: WatchItem[]
  href: string | null
  title: string
  publisher: string
  published: string | null
  time: number
  source: string
}

function fingerprint(href: string | null, title: string, publisher: string) {
  if (!href) return publisher + '|' + title.trim().toLowerCase().replace(/\s+/g, ' ')
  const url = new URL(href)
  url.hash = ''
  for (const key of [...url.searchParams.keys()]) {
    if (/^(utm_|fbclid$|gclid$)/i.test(key)) url.searchParams.delete(key)
  }
  url.searchParams.sort()
  return url.href
}

type HeadlineRecord = Pick<BriefingRecord, 'stock' | 'news' | 'newsSource'>

export function combineHeadlines(records: HeadlineRecord[]) {
  const seen = new Map<string, Headline>()
  for (const { stock, news, newsSource } of records) {
    for (const item of news) {
      const href = safeHttpUrl(item.link)
      const key = fingerprint(href, item.title, item.publisher)
      const prev = seen.get(key)
      const stocks = prev?.stocks ?? []
      if (!stocks.some(s => s.symbol === stock.symbol)) stocks.push(stock)
      const published = item.published_at
      const parsed = published && /(?:Z|[+-]\d\d:\d\d)$/i.test(published) ? Date.parse(published) : NaN
      const time = Number.isFinite(parsed) ? parsed : -1
      if (prev && prev.time >= time) continue
      seen.set(key, { key, stocks, title: item.title, publisher: item.publisher, href, published, time, source: newsSource })
    }
  }
  return Array.from(seen.values()).sort((a, b) => b.time - a.time)
}

export interface HeadlineBatch {
  news: Headline[]
  completed: number
  failed: string[]
  empty: string[]
  stale: string[]
}

export async function loadHeadlines(
  stocks: WatchItem[],
  signal: AbortSignal,
  publish: (batch: HeadlineBatch) => void,
  get: (stock: WatchItem, signal: AbortSignal) => Promise<NewsFeed>,
): Promise<HeadlineBatch> {
  const rows: { stock: WatchItem; feed: NewsFeed | null }[] = []
  const snapshot = (): HeadlineBatch => ({
    completed: rows.length,
    failed: rows.filter(r => !r.feed || r.feed.source === 'unavailable').map(r => r.stock.symbol),
    empty: rows.filter(r => r.feed && r.feed.source !== 'unavailable' && !r.feed.news.length).map(r => r.stock.symbol),
    stale: rows.filter(r => r.feed?.stale).map(r => r.stock.symbol),
    news: combineHeadlines(rows.flatMap(({ stock, feed }) =>
      feed ? [{ stock, news: feed.news, newsSource: feed.source }] : [])),
  })
  await loadInPairs(stocks, signal, async stock => {
    const feed = await get(stock, signal).catch(() => null)
    signal.throwIfAborted()
    rows.push({ stock, feed })
    if (rows.length < stocks.length) publish(snapshot())
  })
  return snapshot()
}

export function upcoming(records: BriefingRecord[]) {
  return records.flatMap(r => {
    const today = r.marketDate
    if (!today) return []
    const entries = [
      { date: r.earningsDate, source: r.earningsSource, type: '실적', stale: r.stale },
      { date: r.dividendDate, source: r.calendarSource, type: '배당락', stale: false },
    ]
    return entries.flatMap(e => e.date && e.date >= today
      ? [{ ...e, date: e.date, stock: r.stock, today: today === e.date }] : [])
  }).sort((a, b) => a.date.localeCompare(b.date))
}
