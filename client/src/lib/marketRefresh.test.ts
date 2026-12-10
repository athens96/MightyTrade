import { describe, expect, it } from 'vitest'
import {
  computeListQuotesIntervalMs,
  computeOverviewIntervalMs,
  computeSelectedQuoteFallbackMs,
  DEFAULT_QUOTE_REFRESH_MS,
  findMissingQuoteSymbols,
  formatTickTime,
  isStale,
  loadRefreshPref,
  mergeRealtimeTick,
  nextRefreshPref,
  seedQuoteFromWatch,
  shouldPauseBackgroundOnError,
} from './marketRefresh'

describe('marketRefresh policy & real-time merge (MT-50)', () => {
  it('uses moderate 20s default and cycles refresh options cleanly', () => {
    const emptyStorage = { getItem: () => null }
    expect(loadRefreshPref(emptyStorage)).toBe(DEFAULT_QUOTE_REFRESH_MS)
    expect(loadRefreshPref({ getItem: () => '30000' })).toBe(30_000)
    expect(loadRefreshPref({ getItem: () => '0' })).toBe(0)
    expect(loadRefreshPref({ getItem: () => '999999' })).toBe(DEFAULT_QUOTE_REFRESH_MS)

    expect(nextRefreshPref(10_000)).toBe(20_000)
    expect(nextRefreshPref(20_000)).toBe(30_000)
    expect(nextRefreshPref(30_000)).toBe(60_000)
    expect(nextRefreshPref(60_000)).toBe(0)
    expect(nextRefreshPref(0)).toBe(10_000)
  })

  it('computes moderate header & background list intervals based on route and session', () => {
    // MarketBar overview
    expect(computeOverviewIntervalMs({ onDashboard: true, anyMarketOpen: true })).toBe(30_000)
    expect(computeOverviewIntervalMs({ onDashboard: true, anyMarketOpen: false })).toBe(60_000)
    expect(computeOverviewIntervalMs({ onDashboard: false, anyMarketOpen: true })).toBe(60_000)
    expect(computeOverviewIntervalMs({ onDashboard: false, anyMarketOpen: false })).toBe(120_000)

    // Watchlist & bot stocks: foreground active respects user pref; background & opposite market are gentler
    expect(
      computeListQuotesIntervalMs({ onDashboard: true, isActiveMarket: true, marketOpen: true, userRefreshMs: 20_000 }),
    ).toBe(20_000)
    expect(
      computeListQuotesIntervalMs({ onDashboard: true, isActiveMarket: false, marketOpen: true, userRefreshMs: 20_000 }),
    ).toBe(60_000)
    expect(
      computeListQuotesIntervalMs({ onDashboard: false, isActiveMarket: true, marketOpen: true, userRefreshMs: 20_000 }),
    ).toBe(45_000)
    expect(
      computeListQuotesIntervalMs({ onDashboard: false, isActiveMarket: true, marketOpen: false, userRefreshMs: 20_000 }),
    ).toBe(90_000)
    expect(
      computeListQuotesIntervalMs({ onDashboard: false, isActiveMarket: false, marketOpen: true, userRefreshMs: 20_000 }),
    ).toBe(90_000)
    expect(
      computeListQuotesIntervalMs({ onDashboard: false, isActiveMarket: true, marketOpen: true, userRefreshMs: 0 }),
    ).toBe(0)
  })

  it('pauses selected-symbol REST fallback when live WS ticks are fresh, and enables fast 3s poll otherwise', () => {
    const now = 1_700_000_050_000
    expect(
      computeSelectedQuoteFallbackMs({
        marketOpen: true,
        streamState: 'connected',
        lastTickAt: now - 2_000,
        now,
      }),
    ).toBe(0)

    // Stale WS (>10s without tick) -> fall back to 3s open / 15s closed
    expect(
      computeSelectedQuoteFallbackMs({
        marketOpen: true,
        streamState: 'connected',
        lastTickAt: now - 12_000,
        now,
      }),
    ).toBe(3_000)

    // Unavailable stream -> 3s when open, 15s when closed
    expect(
      computeSelectedQuoteFallbackMs({
        marketOpen: true,
        streamState: 'unavailable',
        lastTickAt: null,
        now,
      }),
    ).toBe(3_000)
    expect(
      computeSelectedQuoteFallbackMs({
        marketOpen: false,
        streamState: 'unavailable',
        lastTickAt: null,
        now,
      }),
    ).toBe(15_000)
  })

  it('seeds quote immediately from watchlist cache and merges realtime ticks even without prev_close', () => {
    const seeded = seedQuoteFromWatch('KR', '005930', {
      symbol: '005930',
      name: '삼성전자',
      price: 70_000,
      change: 1_000,
      change_pct: 1.45,
      prev_close: 69_000,
      high: 70_500,
      low: 69_500,
    })
    expect(seeded?.price).toBe(70_000)
    expect(seeded?.currency).toBe('KRW')

    // Error row does not seed a fake quote
    expect(seedQuoteFromWatch('KR', '005930', { symbol: '005930', error: 'timeout' })).toBeNull()

    // Live tick updates price, change, change_pct, high/low
    const merged = mergeRealtimeTick(seeded, {
      price: 71_000,
      volume: 15,
      timestamp: '101530',
      currency: 'KRW',
    })
    expect(merged?.price).toBe(71_000)
    expect(merged?.change).toBe(2_000)
    expect(merged?.change_pct).toBeCloseTo((71_000 / 69_000 - 1) * 100, 4)
    expect(merged?.high).toBe(71_000)
    expect(merged?.low).toBe(69_500)

    // Even when base quote has not arrived yet, live tick is still surfaced immediately
    const tickOnly = mergeRealtimeTick(
      null,
      { price: 185.5, volume: 10, timestamp: '2026-12-10T15:00:00Z', currency: 'USD' },
      'US',
      'NVDA',
    )
    expect(tickOnly?.price).toBe(185.5)
    expect(tickOnly?.currency).toBe('USD')
  })

  it('formats Kiwoom HHMMSS and ISO tick timestamps cleanly and identifies background-pausing errors', () => {
    expect(formatTickTime('101530')).toBe('10:15:30')
    expect(formatTickTime('')).toBe('-')
    expect(formatTickTime('2026-12-10T01:23:45Z')).toMatch(/^\d{2}:\d{2}:\d{2}$/)
    expect(isStale(null, 8_000, 10_000)).toBe(true)
    expect(isStale(5_000, 8_000, 10_000)).toBe(false)
    expect(isStale(1_000, 8_000, 10_000)).toBe(true)

    expect(shouldPauseBackgroundOnError({ code: 'toss_credentials_required', status: 409 })).toBe(true)
    expect(shouldPauseBackgroundOnError({ code: 'requires_toss', status: 501 })).toBe(true)
    expect(shouldPauseBackgroundOnError(new Error('network timeout'))).toBe(false)
  })

  it('detects unfetched watchlist/bot symbols without infinitely retrying errored rows (MT-52)', () => {
    const quotes = {
      '005930': { symbol: '005930', price: 186_700 },
      BADSYM: { symbol: 'BADSYM', error: 'stock_not_found' },
    }
    expect(findMissingQuoteSymbols('005930,403870,347850,BADSYM', quotes)).toEqual(['403870', '347850'])
    expect(findMissingQuoteSymbols('005930,BADSYM', quotes)).toEqual([])
    expect(findMissingQuoteSymbols('', quotes)).toEqual([])
  })
})
