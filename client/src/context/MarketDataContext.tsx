import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { useLocation } from 'react-router-dom'
import { autotradeApi, type Bot } from '../api/autotrade'
import { marketApi, type IndexQuote, type MarketRegime, type SessionStatus } from '../api/market'
import type { Candle, Interval, Market, Quote, WatchItem, WatchQuote } from '../api/types'
import { collectMarketBotSymbols } from '../lib/botFunding'
import { AUTO_QUOTE_LIMIT } from '../lib/marketDesk'
import {
  computeListQuotesIntervalMs,
  computeOverviewIntervalMs,
  DASHBOARD_RETURN_STALE_MS,
  findMissingQuoteSymbols,
  isStale,
  loadRefreshPref,
  nextRefreshPref,
  REFRESH_PREF_KEY,
  shouldPauseBackgroundOnError,
  superseded,
  type RefreshMs,
} from '../lib/marketRefresh'

export interface MarketOverview {
  indices: IndexQuote[]
  status: Record<'KR' | 'US', SessionStatus>
}

export interface CachedCandles {
  candles: Candle[]
  provider: string
  updatedAt: number
}

const FOCUS_COOLDOWN_MS = 3_000
const OVERVIEW_COOLDOWN_MS = 8_000
const OPPOSITE_WARM_STAGGER_MS = 1_200
const QUOTE_RETRY_DELAY_MS = 4_000
const MAX_QUOTE_RETRIES = 3
const MAX_CANDLE_CACHE_ENTRIES = 24

function buildSymbolsKey(watchlist: WatchItem[], bots: Bot[], market: Market, extra?: string): string {
  const seen = new Set<string>()
  const list: string[] = []
  const botStocks = collectMarketBotSymbols(bots, market)
  for (const sym of [
    ...watchlist.filter((w) => w.market === market).map((w) => w.symbol),
    ...botStocks.real.map((b) => b.symbol),
    ...botStocks.virtual.map((b) => b.symbol),
  ]) {
    const up = sym.trim().toUpperCase()
    if (up && !seen.has(up)) {
      seen.add(up)
      list.push(up)
      if (list.length >= AUTO_QUOTE_LIMIT) break
    }
  }
  if (extra && !seen.has(extra)) list.push(extra)
  return list.join(',')
}

interface MarketDataContextValue {
  overview: MarketOverview | null
  overviewAt: number | null
  regimes: { KR: MarketRegime; US: MarketRegime } | null
  watchlist: WatchItem[]
  watchlistError: string
  watchlistReady: boolean
  brokerRevision: number
  bots: Bot[]
  activeMarket: Market
  setActiveMarket: (m: Market) => void
  chartInterval: Interval
  setChartInterval: (iv: Interval) => void
  selectedByMarket: Record<Market, WatchItem | null>
  setSelectedForMarket: (m: Market, item: WatchItem | null) => void
  quotesByMarket: Record<Market, Record<string, WatchQuote>>
  lastQuoteAtByMarket: Record<Market, number | null>
  refreshingQuotesByMarket: Record<Market, boolean>
  quotesErrorByMarket: Record<Market, string>
  refreshMs: RefreshMs
  cycleRefreshMs: () => void
  saveWatchlist: (next: WatchItem[]) => Promise<void>
  refreshMarketQuotes: (market: Market, force?: boolean) => Promise<void>
  refreshOverview: (force?: boolean) => Promise<void>
  refreshBots: (force?: boolean) => Promise<void>
  upsertQuote: (market: Market, q: Quote, touchTimestamp?: boolean) => void
  getCachedCandles: (market: Market, symbol: string, interval: Interval) => CachedCandles | null
  putCachedCandles: (market: Market, symbol: string, interval: Interval, candles: Candle[], provider: string) => void
}

const MarketDataContext = createContext<MarketDataContextValue | null>(null)

export function MarketDataProvider({ children }: { children: ReactNode }) {
  const location = useLocation()
  const onDashboard = location.pathname === '/' || location.pathname === '/desk'

  const [overview, setOverview] = useState<MarketOverview | null>(null)
  const [overviewAt, setOverviewAt] = useState<number | null>(null)
  const [regimes, setRegimes] = useState<{ KR: MarketRegime; US: MarketRegime } | null>(null)
  const [watchlist, setWatchlist] = useState<WatchItem[]>([])
  const [watchlistError, setWatchlistError] = useState('')
  const [watchlistReady, setWatchlistReady] = useState(false)
  const [brokerRevision, setBrokerRevision] = useState(0)
  const brokerRevisionRef = useRef(0)
  const savedWatchlist = useRef<WatchItem[]>([])
  const watchSaveQueue = useRef(Promise.resolve())
  const watchRevision = useRef(0)
  const mounted = useRef(true)
  const [bots, setBots] = useState<Bot[]>([])
  const [activeMarket, setActiveMarket] = useState<Market>('KR')
  const [chartInterval, setChartInterval] = useState<Interval>('1d')
  const [selectedByMarket, setSelectedByMarket] = useState<Record<Market, WatchItem | null>>({ KR: null, US: null })
  const [quotesByMarket, setQuotesByMarket] = useState<Record<Market, Record<string, WatchQuote>>>({ KR: {}, US: {} })
  const [lastQuoteAtByMarket, setLastQuoteAtByMarket] = useState<Record<Market, number | null>>({ KR: null, US: null })
  const [refreshingQuotesByMarket, setRefreshingQuotesByMarket] = useState<Record<Market, boolean>>({ KR: false, US: false })
  const [quotesErrorByMarket, setQuotesErrorByMarket] = useState<Record<Market, string>>({ KR: '', US: '' })
  const [refreshMs, setRefreshMs] = useState<RefreshMs>(() => loadRefreshPref())

  const overviewBusyRef = useRef(false)
  const lastOverviewFetchRef = useRef(0)
  const overviewPausedRef = useRef(false)
  const lastBotsFetchRef = useRef(0)

  const quotesBusyRef = useRef<Record<Market, boolean>>({ KR: false, US: false })
  const quotesPendingRef = useRef<Record<Market, boolean>>({ KR: false, US: false })
  const quotesRetryCountRef = useRef<Record<Market, number>>({ KR: 0, US: 0 })
  const quotesRetryTimerRef = useRef<Record<Market, number | undefined>>({ KR: undefined, US: undefined })
  const lastQuoteFetchRef = useRef<Record<Market, number>>({ KR: 0, US: 0 })
  const quotesPausedRef = useRef<Record<Market, boolean>>({ KR: false, US: false })
  const candlesCacheRef = useRef<Map<string, CachedCandles>>(new Map())

  const activeMarketRef = useRef<Market>(activeMarket)
  activeMarketRef.current = activeMarket
  const overviewAtRef = useRef<number | null>(overviewAt)
  overviewAtRef.current = overviewAt
  const lastQuoteAtRef = useRef<Record<Market, number | null>>(lastQuoteAtByMarket)
  lastQuoteAtRef.current = lastQuoteAtByMarket
  const quotesByMarketRef = useRef<Record<Market, Record<string, WatchQuote>>>(quotesByMarket)
  quotesByMarketRef.current = quotesByMarket
  const prevSymbolsKeyRef = useRef<Record<Market, string>>({ KR: '', US: '' })

  const deskSymbol = location.pathname === '/desk' ? selectedByMarket[activeMarket]?.symbol : undefined
  const symbolsKeyByMarket = useMemo<Record<Market, string>>(
    () => ({
      KR: buildSymbolsKey(watchlist, bots, 'KR', activeMarket === 'KR' ? deskSymbol : undefined),
      US: buildSymbolsKey(watchlist, bots, 'US', activeMarket === 'US' ? deskSymbol : undefined),
    }),
    [watchlist, bots, activeMarket, deskSymbol],
  )
  const symbolsKeyRef = useRef(symbolsKeyByMarket)
  symbolsKeyRef.current = symbolsKeyByMarket

  const cycleRefreshMs = useCallback(() => {
    setRefreshMs((cur) => {
      const next = nextRefreshPref(cur)
      try {
        localStorage.setItem(REFRESH_PREF_KEY, String(next))
      } catch {
        // ignore storage errors
      }
      return next
    })
  }, [])

  const setSelectedForMarket = useCallback((m: Market, item: WatchItem | null) => {
    setSelectedByMarket((prev) => {
      const cur = prev[m]
      if (cur?.symbol === item?.symbol && cur?.market === item?.market && cur?.name === item?.name) return prev
      return { ...prev, [m]: item }
    })
  }, [])

  const upsertQuote = useCallback((market: Market, q: Quote, touchTimestamp = false) => {
    if (q.market !== market || !Number.isFinite(q.price) || q.price <= 0) return
    const now = q.receivedAt ?? Date.now()
    setQuotesByMarket((prev) => superseded(prev[market][q.symbol], q, now) ? prev : ({
      ...prev,
      [market]: {
        ...prev[market],
        [q.symbol]: {
          ...q,
          receivedAt: now,
          provider: q.provider ?? prev[market][q.symbol]?.provider,
          error: undefined,
        },
      },
    }))
    if (touchTimestamp) {
      setLastQuoteAtByMarket((prev) => ({ ...prev, [market]: now }))
    }
  }, [])

  const getCachedCandles = useCallback((market: Market, symbol: string, interval: Interval): CachedCandles | null => {
    const key = `${market}:${symbol}:${interval}`
    const hit = candlesCacheRef.current.get(key)
    if (!hit) return null
    // Refresh LRU recency
    candlesCacheRef.current.delete(key)
    candlesCacheRef.current.set(key, hit)
    return hit
  }, [])

  const putCachedCandles = useCallback(
    (market: Market, symbol: string, interval: Interval, candles: Candle[], provider: string) => {
      const key = `${market}:${symbol}:${interval}`
      const map = candlesCacheRef.current
      map.delete(key)
      map.set(key, { candles, provider, updatedAt: Date.now() })
      while (map.size > MAX_CANDLE_CACHE_ENTRIES) {
        const oldest = map.keys().next().value
        if (oldest === undefined) break
        map.delete(oldest)
      }
    },
    [],
  )

  const refreshOverview = useCallback(async (force = false) => {
    if (overviewBusyRef.current) return
    const revision = brokerRevisionRef.current
    if (!force && overviewPausedRef.current) return
    if (!force && Date.now() - lastOverviewFetchRef.current < OVERVIEW_COOLDOWN_MS) return
    if (force) overviewPausedRef.current = false
    overviewBusyRef.current = true
    lastOverviewFetchRef.current = Date.now()
    try {
      const d = await marketApi.overview()
      if (revision !== brokerRevisionRef.current) return
      setOverview(d)
      setOverviewAt(Date.now())
      overviewPausedRef.current = false
    } catch (e) {
      if (revision === brokerRevisionRef.current && shouldPauseBackgroundOnError(e)) overviewPausedRef.current = true
    } finally {
      if (revision === brokerRevisionRef.current) overviewBusyRef.current = false
    }
  }, [])

  const refreshRegimes = useCallback(async (force = false) => {
    if (!force && overviewPausedRef.current) return
    const revision = brokerRevisionRef.current
    try {
      const r = await marketApi.regimes()
      if (revision === brokerRevisionRef.current) setRegimes(r)
    } catch {
      // regimes are optional header pills
    }
  }, [])

  const refreshBots = useCallback(async (force = false) => {
    if (!force && Date.now() - lastBotsFetchRef.current < 10_000) return
    lastBotsFetchRef.current = Date.now()
    try {
      const r = await autotradeApi.bots()
      setBots(r.items)
    } catch {
      // ignore transient errors
    }
  }, [])

  const refreshMarketQuotes = useCallback(async (market: Market, force = false) => {
    if (!mounted.current) return
    const revision = brokerRevisionRef.current
    const key = symbolsKeyRef.current[market]
    if (!key) return
    const missing = findMissingQuoteSymbols(key, quotesByMarketRef.current[market]).length > 0
    if (quotesBusyRef.current[market]) {
      // Never drop a forced or missing-symbol refresh (e.g. bots arriving right after watchlist)
      if (force || missing) quotesPendingRef.current[market] = true
      return
    }
    if (!force && quotesPausedRef.current[market]) return
    if (!force && !missing && Date.now() - lastQuoteFetchRef.current[market] < FOCUS_COOLDOWN_MS) return
    if (force) quotesPausedRef.current[market] = false
    if (quotesRetryTimerRef.current[market] !== undefined) {
      window.clearTimeout(quotesRetryTimerRef.current[market])
      quotesRetryTimerRef.current[market] = undefined
    }
    quotesBusyRef.current[market] = true
    const started = Date.now()
    lastQuoteFetchRef.current[market] = started
    setRefreshingQuotesByMarket((prev) => ({ ...prev, [market]: true }))
    try {
      const { items: rows, provider } = await marketApi.quotes(market, key.split(','))
      if (revision !== brokerRevisionRef.current) return
      const now = Date.now()
      setQuotesByMarket((prev) => {
        const merged = { ...prev[market] }
        for (const q of rows) {
          if (q.market && q.market !== market) continue
          if (superseded(merged[q.symbol], { ...q, provider }, started)) continue
          merged[q.symbol] = { ...q, provider, receivedAt: now }
        }
        quotesByMarketRef.current = { ...quotesByMarketRef.current, [market]: merged }
        return { ...prev, [market]: merged }
      })
      setLastQuoteAtByMarket((prev) => ({ ...prev, [market]: now }))
      setQuotesErrorByMarket((prev) => (prev[market] ? { ...prev, [market]: '' } : prev))
      quotesPausedRef.current[market] = false
      quotesRetryCountRef.current[market] = 0
    } catch (e) {
      if (revision !== brokerRevisionRef.current) return
      const msg = e instanceof Error ? e.message : '시세 불러오기 지연'
      setQuotesErrorByMarket((prev) => ({ ...prev, [market]: msg }))
      if (shouldPauseBackgroundOnError(e)) {
        quotesPausedRef.current[market] = true
      } else {
        // Auto-retry a few times on transient mobile/network failures while list rows are still blank (`…`)
        const stillMissing = findMissingQuoteSymbols(symbolsKeyRef.current[market], quotesByMarketRef.current[market]).length > 0
        if (stillMissing && quotesRetryCountRef.current[market] < MAX_QUOTE_RETRIES) {
          quotesRetryCountRef.current[market] += 1
          quotesRetryTimerRef.current[market] = window.setTimeout(() => {
            quotesRetryTimerRef.current[market] = undefined
            if (document.visibilityState === 'visible') refreshMarketQuotes(market, true)
          }, QUOTE_RETRY_DELAY_MS)
        }
      }
    } finally {
      quotesBusyRef.current[market] = false
      setRefreshingQuotesByMarket((prev) => ({ ...prev, [market]: false }))
      if (quotesPendingRef.current[market]) {
        quotesPendingRef.current[market] = false
        window.setTimeout(() => {
          refreshMarketQuotes(market, true)
        }, 0)
      }
    }
  }, [])

  const saveWatchlist = useCallback(async (next: WatchItem[]) => {
    if (!watchlistReady) {
      setWatchlistError('기존 관심종목을 불러온 뒤에 저장할 수 있습니다.')
      return
    }
    const revision = ++watchRevision.current
    setWatchlist(next)
    // Save in edit order. Only the newest edit may update the visible list.
    watchSaveQueue.current = watchSaveQueue.current.then(async () => {
      if (!mounted.current || revision !== watchRevision.current) return
      try {
        const { items } = await marketApi.saveWatchlist(next)
        savedWatchlist.current = items
        if (revision !== watchRevision.current) return
        setWatchlist(items)
        setWatchlistError('')
      } catch (e) {
        if (revision !== watchRevision.current) return
        setWatchlist(savedWatchlist.current)
        setWatchlistError(e instanceof Error ? e.message : '관심종목 저장 실패')
      }
    })
    await watchSaveQueue.current
  }, [watchlistReady])

  // Initial load right after authentication so header & watchlist are already warm before opening 시세/차트.
  useEffect(() => {
    let alive = true
    mounted.current = true
    marketApi
      .watchlist()
      .then(({ items }) => {
        if (!alive) return
        savedWatchlist.current = items
        setWatchlistReady(true)
        setWatchlist(items)
        setWatchlistError('')
      })
      .catch((e) => { if (alive) setWatchlistError(e instanceof Error ? e.message : '관심종목 불러오기 실패') })
    refreshBots(true)
    refreshOverview(true)
    refreshRegimes(true)

    const botsTimer = window.setInterval(() => {
      if (document.visibilityState === 'visible') refreshBots(false)
    }, 60_000)
    const regimesTimer = window.setInterval(() => {
      if (document.visibilityState === 'visible') refreshRegimes()
    }, 300_000)

    const onBrokerChanged = () => {
      setBrokerRevision(++brokerRevisionRef.current)
      overviewBusyRef.current = false
      overviewPausedRef.current = false
      quotesPausedRef.current = { KR: false, US: false }
      lastQuoteAtRef.current = { KR: null, US: null }
      quotesByMarketRef.current = { KR: {}, US: {} }
      setQuotesByMarket(quotesByMarketRef.current)
      setLastQuoteAtByMarket(lastQuoteAtRef.current)
      setQuotesErrorByMarket({ KR: '', US: '' })
      setRegimes(null)
      setOverview(null)
      setOverviewAt(null)
      candlesCacheRef.current.clear()
      refreshOverview(true)
      refreshRegimes(true)
      refreshMarketQuotes(activeMarketRef.current, true)
      refreshMarketQuotes(activeMarketRef.current === 'KR' ? 'US' : 'KR', true)
    }
    const onBotsChanged = () => {
      refreshBots(true)
    }
    window.addEventListener('mt:broker-changed', onBrokerChanged)
    window.addEventListener('mt:bots-changed', onBotsChanged)
    return () => {
      alive = false
      mounted.current = false
      window.clearInterval(botsTimer)
      window.clearInterval(regimesTimer)
      for (const m of ['KR', 'US'] as Market[]) {
        if (quotesRetryTimerRef.current[m] !== undefined) {
          window.clearTimeout(quotesRetryTimerRef.current[m])
          quotesRetryTimerRef.current[m] = undefined
        }
      }
      window.removeEventListener('mt:broker-changed', onBrokerChanged)
      window.removeEventListener('mt:bots-changed', onBotsChanged)
    }
  }, [refreshBots, refreshOverview, refreshRegimes, refreshMarketQuotes])

  // Keep a default selected symbol ready per market whenever watchlist loads.
  useEffect(() => {
    setSelectedByMarket((prev) => {
      let changed = false
      const next = { ...prev }
      for (const m of ['KR', 'US'] as Market[]) {
        if (!next[m]) {
          const first = watchlist.find((w) => w.market === m) ?? null
          if (first) {
            next[m] = first
            changed = true
          }
        }
      }
      return changed ? next : prev
    })
  }, [watchlist])

  const krOpen = overview?.status.KR.open ?? true
  const usOpen = overview?.status.US.open ?? true
  const anyMarketOpen = krOpen || usOpen

  // Moderate background + foreground refresh for MarketBar header summary (KOSPI/KOSDAQ & session status).
  useEffect(() => {
    const ms = computeOverviewIntervalMs({ onDashboard, anyMarketOpen })
    const timer = window.setInterval(() => {
      if (document.visibilityState === 'visible') refreshOverview()
    }, ms)
    return () => window.clearInterval(timer)
  }, [onDashboard, anyMarketOpen, refreshOverview])

  // Moderate background + foreground refresh for KR & US watchlist/bot quotes.
  useEffect(() => {
    const timers: number[] = []
    const timeouts: number[] = []
    for (const m of ['KR', 'US'] as Market[]) {
      const symKey = symbolsKeyByMarket[m]
      if (!symKey) {
        prevSymbolsKeyRef.current[m] = ''
        continue
      }
      const isActive = m === activeMarket
      const marketOpen = m === 'KR' ? krOpen : usOpen
      const keyChanged = prevSymbolsKeyRef.current[m] !== symKey
      prevSymbolsKeyRef.current[m] = symKey
      const missing = findMissingQuoteSymbols(symKey, quotesByMarketRef.current[m]).length > 0
      // Initial warm-up or newly added symbols (runs even if auto-refresh is off; stagger opposite market)
      if ((lastQuoteAtRef.current[m] === null || keyChanged || missing) && !quotesPausedRef.current[m]) {
        if (isActive) {
          refreshMarketQuotes(m, missing || keyChanged)
        } else {
          timeouts.push(
            window.setTimeout(() => {
              if (document.visibilityState === 'visible') refreshMarketQuotes(m, missing)
            }, OPPOSITE_WARM_STAGGER_MS),
          )
        }
      }
      const ms = computeListQuotesIntervalMs({
        onDashboard,
        isActiveMarket: isActive,
        marketOpen,
        userRefreshMs: refreshMs,
      })
      if (ms > 0) {
        timers.push(
          window.setInterval(() => {
            if (document.visibilityState === 'visible') refreshMarketQuotes(m, false)
          }, ms),
        )
      }
    }
    return () => {
      timers.forEach((t) => window.clearInterval(t))
      timeouts.forEach((t) => window.clearTimeout(t))
    }
  }, [symbolsKeyByMarket, activeMarket, onDashboard, krOpen, usOpen, refreshMs, refreshMarketQuotes])

  // Returning to 시세/차트 or switching KR<->US: keep cached prices visible at 0ms and silently refresh if missing/stale.
  useEffect(() => {
    if (!onDashboard) return
    refreshBots(false)
    if (isStale(overviewAtRef.current, DASHBOARD_RETURN_STALE_MS)) {
      refreshOverview(false)
    }
    const symKey = symbolsKeyRef.current[activeMarket]
    if (symKey) {
      const missing = findMissingQuoteSymbols(symKey, quotesByMarketRef.current[activeMarket]).length > 0
      if (missing || isStale(lastQuoteAtRef.current[activeMarket], DASHBOARD_RETURN_STALE_MS)) {
        refreshMarketQuotes(activeMarket, missing)
      }
    }
  }, [onDashboard, activeMarket, refreshBots, refreshOverview, refreshMarketQuotes])

  // Refresh cleanly when browser tab becomes visible, window focuses, or mobile Safari restores bfcache (pageshow).
  useEffect(() => {
    const onWake = () => {
      if (document.visibilityState !== 'visible') return
      const staleWindow = onDashboard ? DASHBOARD_RETURN_STALE_MS : 20_000
      if (onDashboard) refreshBots(false)
      if (isStale(overviewAtRef.current, staleWindow)) refreshOverview(false)
      const m = activeMarketRef.current
      const symKey = symbolsKeyRef.current[m]
      if (symKey) {
        const missing = findMissingQuoteSymbols(symKey, quotesByMarketRef.current[m]).length > 0
        if (missing || isStale(lastQuoteAtRef.current[m], staleWindow)) {
          refreshMarketQuotes(m, missing)
        }
      }
    }
    document.addEventListener('visibilitychange', onWake)
    window.addEventListener('focus', onWake)
    window.addEventListener('pageshow', onWake)
    return () => {
      document.removeEventListener('visibilitychange', onWake)
      window.removeEventListener('focus', onWake)
      window.removeEventListener('pageshow', onWake)
    }
  }, [onDashboard, refreshBots, refreshOverview, refreshMarketQuotes])

  const value = useMemo<MarketDataContextValue>(
    () => ({
      overview,
      overviewAt,
      regimes,
      watchlist,
      watchlistError,
      watchlistReady,
      brokerRevision,
      bots,
      activeMarket,
      setActiveMarket,
      chartInterval,
      setChartInterval,
      selectedByMarket,
      setSelectedForMarket,
      quotesByMarket,
      lastQuoteAtByMarket,
      refreshingQuotesByMarket,
      quotesErrorByMarket,
      refreshMs,
      cycleRefreshMs,
      saveWatchlist,
      refreshMarketQuotes,
      refreshOverview,
      refreshBots,
      upsertQuote,
      getCachedCandles,
      putCachedCandles,
    }),
    [
      overview,
      overviewAt,
      regimes,
      watchlist,
      watchlistError,
      watchlistReady,
      brokerRevision,
      bots,
      activeMarket,
      chartInterval,
      selectedByMarket,
      setSelectedForMarket,
      quotesByMarket,
      lastQuoteAtByMarket,
      refreshingQuotesByMarket,
      quotesErrorByMarket,
      refreshMs,
      cycleRefreshMs,
      saveWatchlist,
      refreshMarketQuotes,
      refreshOverview,
      refreshBots,
      upsertQuote,
      getCachedCandles,
      putCachedCandles,
    ],
  )

  return <MarketDataContext.Provider value={value}>{children}</MarketDataContext.Provider>
}

export function useMarketData(): MarketDataContextValue {
  const ctx = useContext(MarketDataContext)
  if (!ctx) throw new Error('useMarketData must be used inside MarketDataProvider')
  return ctx
}
