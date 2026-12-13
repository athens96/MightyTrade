import type { Market, WatchItem, WatchQuote } from '../api/types'
import { AUTO_QUOTE_LIMIT, priceOf, validSymbol } from './marketDesk'
import { parseUnits } from './positionSize'

export const MAX_ALERTS = 40
const MAX_HISTORY = 60
const SAMPLE_LIFETIME = 300_000
type Source = 'mock' | 'toss' | 'kiwoom'
const knownSource = (v: unknown): v is Source => v === 'toss' || v === 'kiwoom' || v === 'mock'
type Instrument = Pick<WatchItem, 'market' | 'symbol'>

export interface PriceAlert extends Instrument {
  id: string
  source: Source
  target: number
  direction: 'up' | 'down'
  createdAt: number
  hit: { price: number; at: number } | null
}

export interface AlertFeed {
  watchlist: WatchItem[]
  watchlistReady: boolean
  quotesByMarket: Record<Market, Record<string, WatchQuote>>
  quotesErrorByMarket: Record<Market, string>
  refreshMs: number
}

interface Observation { price: number; at: number; quoteTime: number }
export type Observations = ReadonlyMap<string, Observation>
interface Match { id: string; price: number; at: number }
export type AlertChange =
  | { kind: 'add'; rule: PriceAlert }
  | { kind: 'remove'; id: string }
  | { kind: 'hit'; matches: Match[] }
  | { kind: 'read' }

const dollars = new Intl.NumberFormat('en-US', { minimumFractionDigits: 2, maximumFractionDigits: 4 })
export function formatAlertPrice(market: Market, price: number) {
  return market === 'KR' ? price.toLocaleString('ko-KR') + '원' : dollars.format(price) + '달러'
}

export function readTarget(market: Market, raw: string) {
  const digits = market === 'KR' ? 0 : 4
  const value = parseUnits(raw, digits)
  if (!value || value > BigInt(Number.MAX_SAFE_INTEGER)) return null
  const price = Number(value) / 10 ** digits
  return parseUnits(price.toFixed(digits), digits) === value ? price : null
}

export function alertAccountKey(userId: string) {
  if (!userId.trim()) throw new Error('로그인 정보를 확인할 수 없습니다.')
  return 'price-alerts:v1:' + encodeURIComponent(userId)
}

const positive = (n: unknown): n is number => typeof n === 'number' && Number.isFinite(n) && n > 0
function validRule(item: unknown): item is PriceAlert {
  if (!item || typeof item !== 'object') return false
  const r = item as Partial<PriceAlert>
  return typeof r.id === 'string' && /^[a-z0-9-]{16,64}$/i.test(r.id)
    && (r.market === 'KR' || r.market === 'US') && typeof r.symbol === 'string' && validSymbol(r.market, r.symbol)
    && knownSource(r.source) && (r.direction === 'up' || r.direction === 'down')
    && positive(r.target) && readTarget(r.market, String(r.target)) === r.target
    && positive(r.createdAt) && Number.isSafeInteger(r.createdAt)
    && (r.hit === null || !!r.hit && positive(r.hit.price) && Number.isSafeInteger(r.hit.at)
      && r.hit.at > r.createdAt && r.hit.at < 8.64e15
      && (r.direction === 'up' ? r.hit.price >= r.target : r.hit.price <= r.target))
}

export function decodeAlerts(key: string, value: unknown): PriceAlert[] {
  if (value === undefined) return []
  if (!value || typeof value !== 'object' || !('owner' in value) || value.owner !== key
    || !('items' in value) || !Array.isArray(value.items) || value.items.length > MAX_ALERTS + MAX_HISTORY
    || !value.items.every(validRule) || new Set(value.items.map(r => r.id)).size !== value.items.length) {
    throw new Error('저장된 가격 알림을 확인할 수 없습니다.')
  }
  return value.items
}

interface FeedState { source: Source | null; reason: string; sample: Observation | null }

export function alertSource({ market, symbol }: Instrument, feed: AlertFeed, now: number): FeedState {
  const paused = (reason: string, source: Source | null = null) => ({ reason, source, sample: null })
  if (!feed.watchlistReady) return paused('관심 목록 확인 중')
  const index = feed.watchlist.filter(s => s.market === market).findIndex(s => s.symbol === symbol)
  if (index === -1) return paused('관심종목에 추가 필요')
  if (index >= AUTO_QUOTE_LIMIT) return paused(`관심 목록 첫 ${AUTO_QUOTE_LIMIT}개 밖`)
  const row = feed.quotesByMarket[market]?.[symbol]
  const price = priceOf(row)
  if (row?.symbol !== symbol || row.market !== market || row.currency !== (market === 'KR' ? 'KRW' : 'USD')
    || price === null || !knownSource(row.provider)) return paused('시세 확인 대기')
  const source = row.provider
  if (feed.refreshMs <= 0) return paused('목록 갱신 꺼짐', source)
  if (feed.quotesErrorByMarket[market]) return paused('시세 조회 실패', source)
  const at = row.receivedAt
  const quoteTime = source === 'mock' ? at : (row.time ?? 0) * 1000
  if (!at || !Number.isSafeInteger(at) || at > now || !quoteTime || !Number.isSafeInteger(quoteTime)
    || now - at > SAMPLE_LIFETIME || now - quoteTime > SAMPLE_LIFETIME || quoteTime > now + 60_000) {
    return paused('최근 5분 시세 대기', source)
  }
  return { source, sample: { price, at, quoteTime }, reason: '' }
}

export function detectCrossings(rules: PriceAlert[], previous: Observations, feed: AlertFeed, now: number, resumeAt = 0) {
  const matches: Match[] = []
  const observations = new Map<string, Observation>()
  for (const rule of rules) {
    if (rule.hit) continue
    const { source, sample } = alertSource(rule, feed, now)
    if (source !== rule.source || !sample || sample.at < resumeAt) continue
    const last = previous.get(rule.id)
    if (last && (sample.at <= last.at || sample.quoteTime < last.quoteTime)) {
      observations.set(rule.id, last)
      continue
    }
    observations.set(rule.id, sample)
    if (!last || sample.at <= rule.createdAt || sample.at - last.at > SAMPLE_LIFETIME) continue
    const reached = rule.direction === 'up'
      ? last.price < rule.target && sample.price >= rule.target
      : last.price > rule.target && sample.price <= rule.target
    if (reached) matches.push({ id: rule.id, price: sample.price, at: sample.at })
  }
  return { matches, observations }
}
export function changeAlerts(stored: PriceAlert[], change: AlertChange) {
  const fired: PriceAlert[] = []
  const unchanged = (error = '') => ({ items: stored, fired, error })
  if (change.kind === 'read') return unchanged()
  if (change.kind === 'remove') return { items: stored.filter(r => r.id !== change.id), fired, error: '' }
  if (change.kind === 'add') {
    const { rule } = change
    if (!validRule(rule) || rule.hit || stored.some(r => r.id === rule.id)) return unchanged('알림 조건을 다시 확인하세요.')
    const active = stored.filter(r => !r.hit)
    if (active.length >= MAX_ALERTS) return unchanged(`알림은 한 계정에 최대 ${MAX_ALERTS}개까지 켤 수 있습니다.`)
    if (active.some(r => r.market === rule.market && r.symbol === rule.symbol && r.source === rule.source
      && r.direction === rule.direction && r.target === rule.target)) return unchanged('같은 조건의 알림이 이미 켜져 있습니다.')
    return { items: [rule, ...stored], fired, error: '' }
  }
  const updated = stored.map(rule => {
    const hit = change.matches.find(h => h.id === rule.id)
    if (rule.hit || !hit) return rule
    const next = { ...rule, hit: { price: hit.price, at: hit.at } }
    if (!validRule(next)) return rule
    fired.push(next)
    return next
  })
  if (!fired.length) return unchanged()
  const history = updated.filter(r => r.hit).sort((a, b) => (b.hit?.at ?? 0) - (a.hit?.at ?? 0))
  const items = [...updated.filter(r => !r.hit), ...history.slice(0, MAX_HISTORY)]
  return { items, fired, error: '' }
}
