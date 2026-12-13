import { useCallback, useRef } from 'react'
import { marketApi } from '../api/market'
import type { Market } from '../api/types'
import { useMarketData, type CachedCandles } from '../context/MarketDataContext'
import { dailyBars } from '../lib/deskAnalytics'
import { loadInPairs } from '../lib/deskRequests'
import { useMarketResource } from './useMarketResource'

const TTL = 120_000

export interface DailyReading {
  symbol: string
  data: CachedCandles | null
  error?: string
}

export function useDailyBars(market: Market, symbols: string[]) {
  const { getCachedCandles, putCachedCandles, brokerRevision } = useMarketData()
  const key = symbols.join(',')
  const force = useRef(false)
  const load = useCallback(async (signal: AbortSignal) => {
    const refresh = force.current
    force.current = false
    return loadInPairs(key.split(','), signal, async (symbol): Promise<DailyReading> => {
      const cached = getCachedCandles(market, symbol, '1d')
      if (!refresh && cached?.candles.length && Date.now() - cached.updatedAt < TTL) return { symbol, data: cached }
      try {
        const reading = await marketApi.candles(market, symbol, '1d', 500, signal)
        signal.throwIfAborted()
        const candles = dailyBars(reading.candles)
        if (candles.length < 1) throw new Error('조회된 일봉이 없습니다.')
        putCachedCandles(market, symbol, '1d', candles, reading.provider)
        return { symbol, data: { candles, provider: reading.provider, updatedAt: Date.now() } }
      } catch (err) {
        signal.throwIfAborted()
        return { symbol, data: cached, error: err instanceof Error ? err.message : '일봉 조회 실패' }
      }
    })
  }, [market, key, getCachedCandles, putCachedCandles])
  const state = useMarketResource(key ? `${brokerRevision}:${market}:${key}` : null, load)
  return { ...state, reload: () => { force.current = true; state.reload() } }
}
