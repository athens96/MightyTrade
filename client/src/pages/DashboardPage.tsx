import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { Link } from 'react-router-dom'
import { ApiError } from '../api/client'
import { marketApi } from '../api/market'
import { useMarketResource } from '../hooks/useMarketResource'
import { useVisibleTime } from '../hooks/useVisibleTime'
import { applyCurrentPrice } from '../lib/marketStream'
import { changeOf, delayedSource, reportedTime, signed } from '../lib/marketDesk'
import { sourceName } from '../lib/researchHub'
import MarketBar from '../components/dashboard/MarketBar'
import SidePanel from '../components/dashboard/SidePanel'
import WatchCandle from '../components/dashboard/WatchCandle'
import { useMarketData } from '../context/MarketDataContext'
import { useRealtime } from '../hooks/useRealtime'
import type { Candle, Instrument, Interval, Market, Quote, WatchItem, WatchQuote } from '../api/types'
import { priceFormatter } from '../components/chart/format'
import { settingsApi, type Settings } from '../api/settings'
import IndicatorPanel from '../components/chart/IndicatorPanel'
import ChartDiagnosis from '../components/chart/ChartDiagnosis'
import TradingChart from '../components/chart/TradingChart'
import { DEFAULT_INDICATORS, sanitize, type IndicatorConfig } from '../indicators/registry'
import { FeatureGuideBox } from '../components/GuideBox'
import {
  buildBotChartArtifacts,
  collectMarketBotSymbols,
  extractBotChartOverlay,
  MODE_SHORT_LABEL,
  type BotMarketStock,
} from '../lib/botFunding'
import { FEATURE_GUIDES } from '../lib/featureGuides'
import { investingUrl } from '../lib/externalLinks'
import {
  computeSelectedQuoteFallbackMs,
  WS_TICK_FRESH_MS,
  mergeRealtimeTick,
  seedQuoteFromWatch,
  shouldPauseBackgroundOnError,
} from '../lib/marketRefresh'

const INTERVALS: Interval[] = ['1m', '5m', '15m', '1h', '1d', '1w']
const INTERVAL_HINTS: Record<Interval, string> = {
  '1m': '1분봉: 1분마다 기둥 하나씩 그려 초단기 체결 흐름을 봅니다',
  '5m': '5분봉: 장중 단타 매매에서 가장 많이 보는 단기 흐름입니다',
  '15m': '15분봉: 장중 잔파도를 줄이고 당일 추세를 깔끔하게 봅니다',
  '1h': '1시간봉: 며칠간의 단기 흐름과 지지·저항을 확인합니다',
  '1d': '일봉: 하루 1봉 기준으로 스윙·중기 추세를 보는 기본 차트입니다',
  '1w': '주봉: 1주일 1봉 기준으로 몇 달~몇 년의 큰 흐름을 확인합니다',
}
const DAILY_CHART_REFRESH_MS = 60_000
const INTRADAY_CHART_REFRESH_MS = 15_000
const FOCUS_COOLDOWN_MS = 2_000
// Enough history for long indicators (MA120, Ichimoku 52+26) while showing ~150 bars.
const CHART_LIMIT = 500

function fmtClock(ts: number | null): string {
  if (!ts) return ''
  return new Date(ts).toLocaleTimeString('ko-KR', { hour: '2-digit', minute: '2-digit', second: '2-digit', hour12: false })
}

export default function DashboardPage() {
  const {
    overview,
    brokerRevision,
    watchlist,
    watchlistError,
    bots,
    activeMarket: market,
    setActiveMarket: setMarket,
    chartInterval: interval,
    setChartInterval,
    selectedByMarket,
    setSelectedForMarket,
    quotesByMarket,
    lastQuoteAtByMarket,
    refreshingQuotesByMarket,
    quotesErrorByMarket,
    refreshMs,
    cycleRefreshMs,
    saveWatchlist: saveWatchlistStore,
    refreshMarketQuotes,
    refreshOverview,
    refreshBots,
    upsertQuote,
    getCachedCandles,
    putCachedCandles,
  } = useMarketData()

  const selected = selectedByMarket[market]
  const setSelected = useCallback(
    (item: WatchItem | null) => {
      if (item) setSelectedForMarket(item.market, item)
      else setSelectedForMarket(market, null)
    },
    [market, setSelectedForMarket],
  )

  const quotes = quotesByMarket[market]
  const lastQuoteAt = lastQuoteAtByMarket[market]
  const refreshingQuotes = refreshingQuotesByMarket[market]
  const quotesError = quotesErrorByMarket[market]

  const selectedMarket = selected?.market
  const selectedSymbol = selected?.symbol
  const stockId = selectedMarket && selectedSymbol ? `${brokerRevision}:${selectedMarket}:${selectedSymbol}` : ''
  const chartDataKey = stockId ? `${stockId}:${interval}` : ''
  const [fitSeq, setFitSeq] = useState(0)
  const [candlesState, setCandlesState] = useState<{ key: string; candles: Candle[]; provider: string }>(() => {
    const cached = selectedMarket && selectedSymbol ? getCachedCandles(selectedMarket, selectedSymbol, interval) : null
    return {
      key: cached ? chartDataKey : '',
      candles: cached?.candles ?? [],
      provider: cached?.provider ?? '',
    }
  })
  const [snapshot, setSnapshot] = useState<{ key: string; quote: Quote } | null>(null)
  const quote = snapshot?.key === stockId ? snapshot.quote : null
  const selectedQuoteAt = quote?.receivedAt
  const refetchQuote = useRef<(() => void) | null>(null)
  const [quoteError, setQuoteError] = useState('')
  const [chartError, setChartError] = useState('')
  const [error, setError] = useState('')
  const [needsKey, setNeedsKey] = useState(false)
  const [query, setQuery] = useState('')
  const [results, setResults] = useState<Instrument[]>([])
  const [searching, setSearching] = useState(false)
  const [indicators, setIndicators] = useState<IndicatorConfig[]>(DEFAULT_INDICATORS)
  const [showRealOverlay, setShowRealOverlay] = useState(true)
  const [showVirtualOverlay, setShowVirtualOverlay] = useState(true)
  const settingsRef = useRef<Settings | null>(null)
  const saveTimer = useRef<number | undefined>(undefined)
  const quotesByMarketRef = useRef(quotesByMarket)
  quotesByMarketRef.current = quotesByMarket

  // Never pass stale candles from a previous timeframe/symbol under the new viewKey.
  const activeCandlesData = useMemo(() => {
    if (!chartDataKey) return { candles: [] as Candle[], provider: '' }
    if (candlesState.key === chartDataKey) {
      return { candles: candlesState.candles, provider: candlesState.provider }
    }
    if (selectedMarket && selectedSymbol) {
      const cached = getCachedCandles(selectedMarket, selectedSymbol, interval)
      if (cached) return { candles: cached.candles, provider: cached.provider }
    }
    return { candles: [] as Candle[], provider: '' }
  }, [chartDataKey, candlesState, selectedMarket, selectedSymbol, interval, getCachedCandles])
  const candles = activeCandlesData.candles
  const provider = activeCandlesData.provider

  // Indicator selection is stored per account in /users/me/settings under chart.indicators.
  useEffect(() => {
    settingsApi
      .get()
      .then(({ settings }) => {
        settingsRef.current = settings
        const chart = (settings.chart ?? {}) as { indicators?: unknown }
        if (chart.indicators !== undefined) setIndicators(sanitize(chart.indicators))
      })
      .catch(() => (settingsRef.current = {}))
  }, [])

  const changeIndicators = (next: IndicatorConfig[]) => {
    setIndicators(next)
    window.clearTimeout(saveTimer.current)
    saveTimer.current = window.setTimeout(() => {
      const base = settingsRef.current ?? {}
      const merged = { ...base, chart: { ...((base.chart as object) ?? {}), indicators: next } }
      settingsRef.current = merged
      settingsApi.put(merged).catch((e) => setError(e.message))
    }, 600)
  }

  const items = useMemo(() => watchlist.filter((w) => w.market === market), [watchlist, market])
  const extraStockNames = useMemo(() => {
    const map: Record<string, string> = {}
    for (const w of items) {
      const sym = w.symbol.trim().toUpperCase()
      const nm = w.name?.trim()
      if (sym && nm && nm.toUpperCase() !== sym) map[sym] = nm
    }
    for (const [rawSym, q] of Object.entries(quotes)) {
      const sym = rawSym.trim().toUpperCase()
      const nm = q?.name?.trim()
      if (sym && nm && nm.toUpperCase() !== sym && !map[sym]) map[sym] = nm
    }
    return map
  }, [items, quotes])

  const botStocks = useMemo(
    () => collectMarketBotSymbols(bots, market, extraStockNames),
    [bots, market, extraStockNames],
  )

  useEffect(() => {
    setQuery('')
    if (!selected) {
      if (items[0]) {
        setSelectedForMarket(market, items[0])
      } else {
        const firstBot = botStocks.real[0] ?? botStocks.virtual[0]
        if (firstBot) setSelectedForMarket(market, { market: firstBot.market, symbol: firstBot.symbol, name: firstBot.name })
      }
    }
  }, [market, items, botStocks.real, botStocks.virtual, selected, setSelectedForMarket])

  // Live orderbook/ticks for the selected symbol; the latest tick drives header, watchlist row, and last candle.
  const live = useRealtime(selectedMarket, selectedSymbol, brokerRevision)
  const lastTickAtRef = useRef<number | null>(null)
  lastTickAtRef.current = live.lastTickAt
  const streamStateRef = useRef(live.state)
  streamStateRef.current = live.state
  const selectedMarketOpen = selectedMarket ? (overview?.status[selectedMarket]?.open ?? true) : true
  const selectedMarketOpenRef = useRef(selectedMarketOpen)
  selectedMarketOpenRef.current = selectedMarketOpen

  // Decoupled fast real-time quote fetch for the clicked/selected stock (never blocked by candles!).
  useEffect(() => {
    setQuoteError('')
    setNeedsKey(false)
    setSnapshot(null)
    if (!selectedMarket || !selectedSymbol) return
    const controller = new AbortController()
    let cancelled = false
    let busy = false
    let paused = false
    let timer: number | undefined

    // Immediately show pre-warmed watchlist quote so clicking a stock has 0ms blank flash.
    const seeded = seedQuoteFromWatch(selectedMarket, selectedSymbol, quotesByMarketRef.current[selectedMarket]?.[selectedSymbol])
    if (seeded) setSnapshot({ key: stockId, quote: seeded })

    const fetchQuote = async () => {
      if (cancelled || busy || paused) return
      busy = true
      try {
        const started = Date.now()
        const { quote: fresh } = await marketApi.quote(selectedMarket, selectedSymbol, controller.signal)
        if (cancelled) return
        if (lastTickAtRef.current && lastTickAtRef.current > started) return
        setSnapshot(prev => prev?.key === stockId && prev.quote.time > fresh.time ? prev : { key: stockId, quote: fresh })
        upsertQuote(selectedMarket, fresh, true)
        setQuoteError('')
        setNeedsKey(false)
      } catch (e) {
        if (cancelled) return
        if (e instanceof ApiError && e.code === 'toss_credentials_required') setNeedsKey(true)
        if (shouldPauseBackgroundOnError(e)) paused = true
        setQuoteError(e instanceof Error ? e.message : '시세 조회 실패')
      } finally {
        busy = false
      }
    }

    const scheduleNext = () => {
      if (cancelled || paused) return
      const fallbackMs = computeSelectedQuoteFallbackMs({
        marketOpen: selectedMarketOpenRef.current,
        streamState: streamStateRef.current,
        lastTickAt: lastTickAtRef.current,
      })
      const delay = fallbackMs > 0 ? fallbackMs : 3_000
      timer = window.setTimeout(async () => {
        if (cancelled || paused) return
        const dueMs = computeSelectedQuoteFallbackMs({
          marketOpen: selectedMarketOpenRef.current,
          streamState: streamStateRef.current,
          lastTickAt: lastTickAtRef.current,
        })
        if (dueMs > 0 && document.visibilityState === 'visible') {
          await fetchQuote()
        }
        scheduleNext()
      }, delay)
    }

    refetchQuote.current = () => {
      if (busy) return
      paused = false
      window.clearTimeout(timer)
      fetchQuote().finally(scheduleNext)
    }
    refetchQuote.current()

    const onVisible = () => {
      if (document.visibilityState === 'visible') fetchQuote()
    }
    document.addEventListener('visibilitychange', onVisible)
    return () => {
      cancelled = true
      controller.abort()
      refetchQuote.current = null
      if (timer !== undefined) window.clearTimeout(timer)
      document.removeEventListener('visibilitychange', onVisible)
    }
  }, [selectedMarket, selectedSymbol, stockId, upsertQuote])

  // Decoupled chart candles loader with instant LRU cache hydration and periodic refresh.
  useEffect(() => {
    if (!selectedMarket || !selectedSymbol) {
      setCandlesState({ key: '', candles: [], provider: '' })
      return
    }
    const targetKey = chartDataKey
    const controller = new AbortController()
    setChartError('')
    let cancelled = false
    let busy = false
    let lastFetch = 0

    const cached = getCachedCandles(selectedMarket, selectedSymbol, interval)
    if (cached) {
      setCandlesState({ key: targetKey, candles: cached.candles, provider: cached.provider })
    } else {
      setCandlesState({ key: '', candles: [], provider: '' })
    }

    const loadCandles = (force = false) => {
      if (cancelled || busy) return
      if (!force && Date.now() - lastFetch < FOCUS_COOLDOWN_MS) return
      busy = true
      lastFetch = Date.now()
      marketApi
        .candles(selectedMarket, selectedSymbol, interval, CHART_LIMIT, controller.signal)
        .then((c) => {
          if (cancelled) return
          setCandlesState({ key: targetKey, candles: c.candles, provider: c.provider })
          putCachedCandles(selectedMarket, selectedSymbol, interval, c.candles, c.provider)
          setChartError('')
        })
        .catch((e) => {
          if (cancelled) return
          if (e instanceof ApiError && e.code === 'toss_credentials_required') setNeedsKey(true)
          setChartError(e.message)
        })
        .finally(() => {
          busy = false
        })
    }

    loadCandles(true)
    const onVisible = () => {
      if (document.visibilityState === 'visible') loadCandles()
    }
    document.addEventListener('visibilitychange', onVisible)
    const chartMs = refreshMs > 0 ? (interval === '1d' || interval === '1w' ? DAILY_CHART_REFRESH_MS : INTRADAY_CHART_REFRESH_MS) : 0
    const timer =
      chartMs > 0
        ? window.setInterval(() => {
            if (document.visibilityState === 'visible') loadCandles()
          }, chartMs)
        : undefined
    return () => {
      cancelled = true
      controller.abort()
      document.removeEventListener('visibilitychange', onVisible)
      if (timer !== undefined) window.clearInterval(timer)
    }
  }, [chartDataKey, selectedMarket, selectedSymbol, interval, refreshMs, getCachedCandles, putCachedCandles])

  // If the pre-warmed watchlist poll lands before the first single-quote response, immediately seed the header.
  useEffect(() => {
    if (!selectedMarket || !selectedSymbol || quote !== null) return
    const seeded = seedQuoteFromWatch(selectedMarket, selectedSymbol, quotesByMarket[selectedMarket]?.[selectedSymbol])
    if (seeded) setSnapshot({ key: stockId, quote: seeded })
  }, [selectedMarket, selectedSymbol, stockId, quote, quotesByMarket])

  // Debounced symbol search (KR: 코드/종목명, US: 티커/한글명).
  useEffect(() => {
    const q = query.trim()
    if (!q) return setResults([])
    let cancelled = false
    const timer = window.setTimeout(() => {
      setSearching(true)
      marketApi
        .search(market, q)
        .then(({ items: found }) => !cancelled && setResults(found))
        .catch((e) => !cancelled && setError(e.message))
        .finally(() => !cancelled && setSearching(false))
    }, 300)
    return () => {
      cancelled = true
      window.clearTimeout(timer)
    }
  }, [query, market])

  const saveWatchlist = (next: WatchItem[]) => {
    saveWatchlistStore(next)
  }

  const addItem = (inst: Instrument) => {
    const item: WatchItem = { market: inst.market, symbol: inst.symbol, name: inst.name }
    if (!watchlist.some((w) => w.market === item.market && w.symbol === item.symbol)) {
      saveWatchlist([...watchlist, item])
    }
    setSelected(item)
    setQuery('')
  }

  const removeItem = (item: WatchItem) => {
    const next = watchlist.filter((w) => !(w.market === item.market && w.symbol === item.symbol))
    saveWatchlist(next)
    if (selected?.symbol === item.symbol) setSelected(next.find((w) => w.market === market) ?? null)
  }

  const prevClose = quote?.prev_close && quote.prev_close > 0 ? quote.prev_close : null
  const lastTick = live.lastTickAt != null ? live.ticks[0] : undefined
  const shown = useMemo(() => mergeRealtimeTick(quote, lastTick, selectedMarket, selectedSymbol, live.lastTickAt ?? 0),
    [quote, lastTick, selectedMarket, selectedSymbol, live.lastTickAt])
  const changePct = changeOf(shown ?? undefined)
  const now = useVisibleTime(5_000)

  useEffect(() => {
    if (selectedMarket && shown && shown !== quote && live.lastTickAt) upsertQuote(selectedMarket, shown)
  }, [selectedMarket, shown, quote, live.lastTickAt, upsertQuote])

  const liveCandles = useMemo(() => applyCurrentPrice(candles, shown, interval, provider),
    [candles, shown, interval, provider])

  const loadWarnings = useCallback((signal: AbortSignal) => selectedMarket && selectedSymbol
    ? marketApi.warnings(selectedMarket, selectedSymbol, signal).then(r => r.items)
    : Promise.resolve([]), [selectedMarket, selectedSymbol])
  const warningData = useMarketResource(stockId || null, loadWarnings)
  const warnings = warningData.data ?? []

  const botOverlay = useMemo(
    () => (selected ? extractBotChartOverlay(bots, selected.market, selected.symbol) : { real: [], virtual: [] }),
    [bots, selected],
  )
  // Only show bots in the chart strip that are currently holding or actively watching this stock.
  const activeRealOverlay = useMemo(() => botOverlay.real.filter((e) => e.held || e.watching), [botOverlay.real])
  const activeVirtualOverlay = useMemo(() => botOverlay.virtual.filter((e) => e.held || e.watching), [botOverlay.virtual])
  const hasBotOverlay = activeRealOverlay.length > 0 || activeVirtualOverlay.length > 0
  const chartBotArtifacts = useMemo(
    () =>
      buildBotChartArtifacts(
        { real: activeRealOverlay, virtual: activeVirtualOverlay },
        liveCandles,
        {
          showReal: showRealOverlay,
          showVirtual: showVirtualOverlay,
        },
      ),
    [activeRealOverlay, activeVirtualOverlay, liveCandles, showRealOverlay, showVirtualOverlay],
  )
  const fmtMarketPx = useMemo(() => priceFormatter(selected?.market ?? market), [selected?.market, market])
  const fmtRowPrice = useMemo(() => priceFormatter(market), [market])

  const handleManualRefresh = () => {
    refreshBots(true)
    refreshMarketQuotes(market, true)
    refreshOverview(true)
    refetchQuote.current?.()
  }

  const renderBotStockRow = (b: BotMarketStock) => {
    const rowQuote: WatchQuote | undefined =
      selected?.market === b.market && selected?.symbol === b.symbol && shown
        ? shown
        : quotes[b.symbol]
    const livePx = !rowQuote?.error ? rowQuote?.price : undefined
    const holdRet = b.held && b.avgEntryPrice && livePx ? (livePx / b.avgEntryPrice - 1) * 100 : null
    const chg = changeOf(rowQuote) ?? 0
    const chgCls = chg > 0 ? 'up' : chg < 0 ? 'down' : 'muted'
    const displayName =
      b.name && b.name.toUpperCase() !== b.symbol.toUpperCase()
        ? b.name
        : rowQuote?.name?.trim() || extraStockNames[b.symbol.toUpperCase()] || b.symbol
    return (
      <li
        key={`${b.funding}:${b.symbol}`}
        className={`bot-wl-row ${b.funding}${selected?.symbol === b.symbol && selected?.market === b.market ? ' active' : ''}`}
        title={`${displayName} (${b.symbol}) · ${b.funding === 'real' ? '💰 실제 투자' : '🧪 가상 투자'} 봇 (${b.botNames.join(', ')})${b.held && b.avgEntryPrice ? ` · 보유 ${b.totalQty.toLocaleString()}주 · 평단 ${priceFormatter(b.market)(b.avgEntryPrice)}` : ' · 신호 감시 중'}`}
        onClick={() => setSelected({ market: b.market, symbol: b.symbol, name: displayName })}
      >
        <WatchCandle q={rowQuote} market={market} />
        <div className="bot-wl-body">
          <div className="bot-wl-top">
            <span className="bot-wl-name">{displayName}</span>
            <span className="bot-wl-price">
              {livePx !== undefined ? fmtRowPrice(livePx) : rowQuote?.error ? '-' : '…'}
            </span>
          </div>
          <div className="bot-wl-bottom">
            <span className="muted small bot-wl-meta">
              <span>{b.symbol}</span>
              {b.held ? (
                <span className={`bot-wl-pill ${b.funding}`}>
                  보유 {b.totalQty.toLocaleString()}주
                  {holdRet != null && ` ${holdRet >= 0 ? '+' : ''}${holdRet.toFixed(1)}%`}
                </span>
              ) : (
                <span className="bot-wl-pill watch">감시 {b.botCount}봇</span>
              )}
            </span>
            {livePx !== undefined && (
              <span className={`small bot-wl-chg ${chgCls}`}>
                {signed(changeOf(rowQuote))}
              </span>
            )}
          </div>
        </div>
      </li>
    )
  }

  const selectedDisplayName = selected
    ? selected.name && selected.name.toUpperCase() !== selected.symbol.toUpperCase()
      ? selected.name
      : extraStockNames[selected.symbol.toUpperCase()] ?? shown?.name ?? selected.symbol
    : ''

  const refreshLabel = refreshMs > 0 ? `목록 ${refreshMs / 1000}초` : '목록 꺼짐'
  const reported = reportedTime(shown)
  const delayed = delayedSource(shown, now, selectedMarketOpen)
  const latestSelectedAt = Math.max(live.lastTickAt ?? 0, selectedQuoteAt ?? 0) || null
  const liveBadge = useMemo(() => {
    if (!selected) return null
    if (shown?.provider === 'mock' || provider === 'mock') {
      return { tone: 'idle', text: '모의 시세', tip: '화면 연습용으로 만들어진 가격입니다.' }
    }
    if (delayed) return { tone: 'idle', text: '시세 지연', tip: '증권사 기준 시각이 현재와 다릅니다. 가격을 다시 확인하세요.' }
    if (live.state === 'connected' && live.lastTickAt != null && now - live.lastTickAt < WS_TICK_FRESH_MS) {
      return { tone: 'live', text: '체결 수신', tip: `최근 체결을 ${fmtClock(live.lastTickAt)}에 받았습니다.` }
    }
    const seconds = selectedMarketOpen ? 3 : 15
    const stale = quoteError || (latestSelectedAt && now - latestSelectedAt > Math.max(seconds * 3000, 20_000))
    return {
      tone: stale ? 'idle' : 'poll',
      text: stale ? '시세 지연' : `${seconds}초 조회`,
      tip: latestSelectedAt ? `마지막 수신 ${fmtClock(latestSelectedAt)} · 증권사 시세는 지연될 수 있습니다.` : '선택한 종목의 시세를 확인하고 있습니다.',
    }
  }, [selected, live.state, live.lastTickAt, selectedMarketOpen, latestSelectedAt, now, quoteError, shown?.provider, provider, delayed])

  const shownError = error || quoteError || chartError || watchlistError

  return (
    <div className="dashboard">
      <aside className="sidebar">
        <div className="tabs">
          {(['KR', 'US'] as Market[]).map((m) => (
            <button
              key={m}
              className={m === market ? 'active' : ''}
              title={m === 'KR' ? '국내(코스피·코스닥) 주식과 ETF 시세를 봅니다' : '미국(나스닥·뉴욕) 주식과 ETF 시세를 봅니다'}
              onClick={() => setMarket(m)}
            >
              {m === 'KR' ? '국내' : '미국'}
            </button>
          ))}
        </div>

        <div className="search">
          <input
            className="search-input"
            placeholder={market === 'KR' ? '종목명 / 코드 검색' : '티커 / 영문명 / 한글명 검색'}
            title="종목 이름, 6자리 코드(예: 005930), 또는 미국 티커·영문명을 입력해 관심종목에 추가합니다"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
          />
          {query.trim() && (
            <ul className="search-results">
              {searching && results.length === 0 && <li className="muted">검색 중… (첫 검색은 몇 초 걸려요)</li>}
              {!searching && results.length === 0 && <li className="muted">결과 없음</li>}
              {results.map((r) => (
                <li key={r.symbol} title="클릭하면 관심종목에 추가하고 바로 차트를 엽니다" onClick={() => addItem(r)}>
                  <span>
                    {r.name}
                    {r.english_name && r.english_name !== r.name && <span className="muted small"> · {r.english_name}</span>}
                  </span>
                  <span className="muted">{r.symbol} · {r.exchange}</span>
                </li>
              ))}
            </ul>
          )}
        </div>

        <div className="wl-toolbar">
          <button
            type="button"
            className={`wl-live-btn ${refreshMs > 0 ? 'on' : ''}`}
            onClick={cycleRefreshMs}
            title="클릭하여 종목 목록 자동 갱신 주기를 변경합니다 (10초 → 20초 → 30초 → 60초 → 꺼짐). 다른 탭에 있을 때도 적정 주기로 미리 갱신해 두고, 종목을 누르면 실시간으로 표시됩니다."
          >
            <i className={`dot ${refreshMs > 0 ? 'on' : ''}`} aria-hidden />
            {refreshLabel}
          </button>
          <span className="muted small wl-updated" title="종목 목록 시세가 마지막으로 갱신된 시각">
            {lastQuoteAt ? fmtClock(lastQuoteAt) : '불러오는 중'}
          </span>
          <button
            type="button"
            className={`wl-refresh-btn ${refreshingQuotes ? 'spin' : ''}`}
            onClick={handleManualRefresh}
            disabled={refreshingQuotes}
            title="지금 바로 상단 지수와 종목 목록 시세를 새로 불러옵니다"
            aria-label="시세 즉시 새로고침"
          >
            ↻
          </button>
        </div>
        {quotesError && (
          <p className="small warn" style={{ marginTop: 6 }} title={quotesError}>
            시세 갱신 지연: {quotesError}
          </p>
        )}

        {(botStocks.real.length > 0 || botStocks.virtual.length > 0) && (
          <div className="dash-bot-sections">
            {botStocks.real.length > 0 && (
              <div className="dash-bot-group real">
                <div className="dash-bot-group-head real">
                  <span>💰 봇 실제 투자 ({botStocks.real.length})</span>
                  <Link to="/auto" className="muted small">관리 →</Link>
                </div>
                <ul className="watchlist dash-bot-list">{botStocks.real.map(renderBotStockRow)}</ul>
              </div>
            )}
            {botStocks.virtual.length > 0 && (
              <div className="dash-bot-group virtual">
                <div className="dash-bot-group-head virtual">
                  <span>🧪 봇 가상 투자 ({botStocks.virtual.length})</span>
                  <Link to="/auto" className="muted small">관리 →</Link>
                </div>
                <ul className="watchlist dash-bot-list">{botStocks.virtual.map(renderBotStockRow)}</ul>
              </div>
            )}
            <div className="dash-wl-head muted small">관심종목 ({items.length})</div>
          </div>
        )}

        <ul className="watchlist">
          {items.map((w) => {
            const rowQuote: WatchQuote | undefined =
              selected?.market === w.market && selected?.symbol === w.symbol && shown
                ? shown
                : quotes[w.symbol]
            return (
              <li
                key={w.symbol}
                className={selected?.symbol === w.symbol ? 'active' : ''}
                title={`${w.name} (${w.symbol}) 차트와 실시간 호가 열기`}
                onClick={() => setSelected(w)}
              >
                <WatchCandle q={rowQuote} market={market} />
                <div className="wl-left">
                  <span className="wl-name">{w.name}</span>
                  <span className="muted small">
                    {w.symbol}
                    <button
                      className="remove"
                      title="관심종목에서 삭제"
                      onClick={(e) => {
                        e.stopPropagation()
                        removeItem(w)
                      }}
                    >
                      ×
                    </button>
                  </span>
                </div>
                <WatchPrice q={rowQuote} market={market} />
              </li>
            )
          })}
        </ul>
      </aside>

      <section className="chart-panel">
        <MarketBar />
        <div className="chart-header">
          <h2>{selected ? (selectedDisplayName !== selected.symbol ? `${selectedDisplayName} (${selected.symbol})` : selected.symbol) : '종목을 선택하세요'}</h2>
          {selected && <Link to="/desk" className="ext-link" title="이 종목의 뉴스, 공시, 재무제표, 수익률 비교를 엽니다.">마켓 데스크</Link>}
          {selected && (
            <a className="ext-link" href={investingUrl(selected.market, selected.symbol)} target="_blank" rel="noopener noreferrer" title="Investing.com에서 종목 정보 보기">
              Investing ↗
            </a>
          )}
          {shown && (
            <span className={changePct === null || !changePct ? '' : changePct > 0 ? 'up' : 'down'}>
              {fmtMarketPx(shown.price)} {shown.currency} {changePct === null ? '(전일가 없음)' : `(${signed(changePct)})`}
            </span>
          )}
          {liveBadge && (
            <span className={`chart-live-badge ${liveBadge.tone}`} title={liveBadge.tip}>
              <i className={`dot ${liveBadge.tone === 'idle' ? '' : 'on'}`} aria-hidden />
              {liveBadge.text}
            </span>
          )}
          {warningData.error && <span className="small muted" title={warningData.error}>투자 경고 확인 불가</span>}
          {warnings.map((w) => (
            <span key={w.type} className={`badge-warn ${w.level}`} title={w.end ? `${w.start ?? ''} ~ ${w.end}` : w.start ?? ''}>
              ⚠ {w.label}
            </span>
          ))}
          <div className="spacer" />
          <IndicatorPanel value={indicators} onChange={changeIndicators} />
          <div className="tabs">
            {INTERVALS.map((i) => (
              <button
                key={i}
                className={i === interval ? 'active' : ''}
                title={INTERVAL_HINTS[i]}
                onClick={() => {
                  setChartInterval(i)
                  setFitSeq((s) => s + 1)
                }}
              >
                {i}
              </button>
            ))}
          </div>
        </div>
        {needsKey ? (
          <p className="error">
            토스증권 API 키가 등록되지 않았습니다. <Link to="/settings">설정에서 등록하기 →</Link>
          </p>
        ) : (
          shownError && <p className="error">{shownError}</p>
        )}
        <ChartDiagnosis
          candles={liveCandles}
          market={selected?.market ?? market}
          interval={interval}
          livePrice={shown?.price ?? null}
          activeIndicators={indicators}
        />
        {hasBotOverlay && (
          <div className="bot-chart-strip">
            {activeRealOverlay.length > 0 && (
              <div className="bot-chart-lane real">
                <div className="bot-chart-lane-head">
                  <span className="funding-pill real">💰 실제 투자 봇</span>
                  <button
                    type="button"
                    className={`small funding-filter-btn real${showRealOverlay ? ' active' : ''}`}
                    title="차트에서 실제 투자 봇의 평균 진입가 실선과 매매 마커를 켜거나 끕니다"
                    onClick={() => setShowRealOverlay((v) => !v)}
                  >
                    {showRealOverlay ? '차트 표시 중 ✓' : '차트 숨김'}
                  </button>
                </div>
                <div className="bot-chart-chips">
                  {activeRealOverlay.map((e) => {
                    const px = shown?.price ?? e.lastPrice
                    const ret = e.held && e.entryPrice > 0 && px ? (px / e.entryPrice - 1) * 100 : e.returnPct
                    return (
                      <span key={e.botId} className="bot-chart-chip real">
                        <b>{e.botName}</b>
                        <span className={`mode-badge compact ${e.mode}`}>{MODE_SHORT_LABEL[e.mode]}</span>
                        {e.held ? (
                          <span>
                            {e.qty.toLocaleString()}주 · 평단 {fmtMarketPx(e.entryPrice)}
                            {ret != null && (
                              <b className={ret >= 0 ? ' up' : ' down'}> ({ret >= 0 ? '+' : ''}{ret.toFixed(2)}%)</b>
                            )}
                          </span>
                        ) : (
                          <span className="muted">{e.enabled ? '감시 중' : '대기'}</span>
                        )}
                      </span>
                    )
                  })}
                </div>
              </div>
            )}
            {activeVirtualOverlay.length > 0 && (
              <div className="bot-chart-lane virtual">
                <div className="bot-chart-lane-head">
                  <span className="funding-pill virtual">🧪 가상 투자 봇</span>
                  <button
                    type="button"
                    className={`small funding-filter-btn virtual${showVirtualOverlay ? ' active' : ''}`}
                    title="차트에서 가상(모의) 투자 봇의 평균 진입가 점선과 매매 마커를 켜거나 끕니다"
                    onClick={() => setShowVirtualOverlay((v) => !v)}
                  >
                    {showVirtualOverlay ? '차트 표시 중 ✓' : '차트 숨김'}
                  </button>
                </div>
                <div className="bot-chart-chips">
                  {activeVirtualOverlay.map((e) => {
                    const px = shown?.price ?? e.lastPrice
                    const ret = e.held && e.entryPrice > 0 && px ? (px / e.entryPrice - 1) * 100 : e.returnPct
                    return (
                      <span key={e.botId} className="bot-chart-chip virtual">
                        <b>{e.botName}</b>
                        {e.held ? (
                          <span>
                            {e.qty.toLocaleString()}주 · 평단 {fmtMarketPx(e.entryPrice)}
                            {ret != null && (
                              <b className={ret >= 0 ? ' up' : ' down'}> ({ret >= 0 ? '+' : ''}{ret.toFixed(2)}%)</b>
                            )}
                          </span>
                        ) : (
                          <span className="muted">{e.enabled ? '감시 중' : '대기'}</span>
                        )}
                      </span>
                    )
                  })}
                </div>
              </div>
            )}
          </div>
        )}
        <TradingChart
          candles={liveCandles}
          market={selected?.market ?? market}
          interval={interval}
          indicators={indicators}
          viewKey={`${chartDataKey}:${fitSeq}`}
          priceLines={chartBotArtifacts.priceLines}
          markers={chartBotArtifacts.markers}
        />
        <p className="muted small">
          차트 출처 {sourceName(provider)}{latestSelectedAt && ` · 시세 수신 ${fmtClock(latestSelectedAt)}`}
          {reported ? ` · 한국 ${reported} 기준` : shown && shown.provider !== 'mock' && provider !== 'mock' && ' · 원본 시각 미제공'}
        </p>
        <FeatureGuideBox guide={FEATURE_GUIDES.dashboard} />
      </section>
      {selected && (
        <SidePanel key={stockId} market={selected.market} symbol={selected.symbol} name={selectedDisplayName} lastPrice={delayed || quoteError ? null : shown?.price ?? null}
          live={live} now={now} mockQuote={shown?.provider === 'mock' || provider === 'mock'} prevClose={prevClose} />
      )}
    </div>
  )
}

function WatchPrice({ q, market }: { q?: WatchQuote; market: Market }) {
  const prevPriceRef = useRef<number | undefined>(undefined)
  const [flash, setFlash] = useState<'up' | 'down' | ''>('')

  useEffect(() => {
    const px = q?.price
    if (px === undefined || q?.error) return
    const prev = prevPriceRef.current
    prevPriceRef.current = px
    if (prev !== undefined && px !== prev) {
      setFlash(px > prev ? 'up' : 'down')
      const t = window.setTimeout(() => setFlash(''), 650)
      return () => window.clearTimeout(t)
    }
  }, [q?.price, q?.error])

  if (!q) return <div className="wl-right muted small">…</div>
  if (q.error || q.price === undefined) return <div className="wl-right muted small" title={q.error}>-</div>
  const fmt = priceFormatter(market)
  const ch = changeOf(q) ?? 0
  const cls = ch > 0 ? 'up' : ch < 0 ? 'down' : 'muted'
  return (
    <div className={`wl-right${flash ? ` wl-flash-${flash}` : ''}`}>
      <span className="wl-price">{fmt(q.price)}</span>
      <span className={`small ${cls}`}>
        {signed(changeOf(q))}
      </span>
    </div>
  )
}
