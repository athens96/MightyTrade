import { useEffect, useMemo, useState } from 'react'
import { marketApi } from '../api/market'
import type { Instrument, Market, WatchItem } from '../api/types'
import { findStocks } from '../lib/marketDesk'

export function useSymbolSearch(market: Market, query: string, local: WatchItem[]) {
  const q = query.trim().slice(0, 60)
  const key = `${market}:${q}`
  const [answer, setAnswer] = useState<{ key: string; items: Instrument[]; error: string } | null>(null)

  useEffect(() => {
    if (!q) return
    const controller = new AbortController()
    const timer = window.setTimeout(async () => {
      try {
        const { items } = await marketApi.search(market, q, controller.signal)
        if (!controller.signal.aborted) setAnswer({ key, items, error: '' })
      } catch (err) {
        if (!controller.signal.aborted) {
          setAnswer({ key, items: [], error: err instanceof Error ? err.message : '종목 검색을 마치지 못했습니다.' })
        }
      }
    }, 300)
    return () => {
      controller.abort()
      window.clearTimeout(timer)
    }
  }, [key, market, q])

  const current = q && answer?.key === key ? answer : null
  const stocks = useMemo(() => findStocks({ market, query: q, local, remote: current?.items ?? [] }), [market, q, local, current])
  return { stocks, searching: !!q && !current, error: current?.error ?? '' }
}
