import { useEffect, useState } from 'react'
import { marketApi, type OrderBook, type Tick } from '../api/market'
import type { Market } from '../api/types'
import { parseBook, parseTick, tradeMillis } from '../lib/marketStream'

export type StreamState = 'connecting' | 'connected' | 'reconnecting' | 'unavailable'

interface WireData {
  key: string
  book: OrderBook | null
  ticks: Tick[]
  state: StreamState
  lastTickAt: number | null
  lastOrderbookAt: number | null
}

function empty(key: string): WireData {
  return { key, book: null, ticks: [], state: 'connecting', lastTickAt: null, lastOrderbookAt: null }
}

function readEvent(event: MessageEvent): unknown {
  try { return JSON.parse(event.data) } catch { return null }
}

export function useRealtime(market: Market | undefined, symbol: string | undefined, brokerRevision: number) {
  const key = [brokerRevision, market, symbol].join(':')
  const [data, setData] = useState(() => empty(key))

  useEffect(() => {
    setData(empty(key))
    if (!market || !symbol) return
    const controller = new AbortController()
    const { signal } = controller
    const update = (fn: (prev: WireData) => WireData) => {
      if (!signal.aborted) setData(prev => prev.key === key ? fn(prev) : prev)
    }

    marketApi.orderbook(market, symbol, signal).then(result => {
      const book = parseBook(result.orderbook, market, symbol)
      const ticks = (Array.isArray(result.trades) ? result.trades : []).map(item => parseTick(item, market, symbol))
        .filter((t): t is Tick => !!t).slice(0, 60)
      const now = Date.now()
      // A slow initial request must never replace a newer streaming book or tick.
      update(prev => ({ ...prev, book: prev.book ?? book, ticks: prev.lastTickAt ? prev.ticks : ticks,
        lastOrderbookAt: prev.lastOrderbookAt ?? (book ? now : null) }))
    }).catch(() => {
      update(prev => prev.state === 'connecting' ? { ...prev, state: 'unavailable' } : prev)
    })

    const es = new EventSource(`/api/realtime/stream?${new URLSearchParams({ market, symbol })}`)
    es.addEventListener('status', e => {
      const msg = readEvent(e)
      if (!msg || typeof msg !== 'object' || !('state' in msg)) return
      const { state } = msg
      if (state === 'connected' || state === 'connecting' || state === 'reconnecting' || state === 'unavailable') {
        update(prev => ({ ...prev, state }))
      }
    })
    es.addEventListener('orderbook', e => {
      const book = parseBook(readEvent(e), market, symbol)
      if (!book) return
      const now = Date.now()
      const time = tradeMillis(book.timestamp)
      update(prev => time != null && time < (tradeMillis(prev.book?.timestamp) ?? 0)
        ? prev : { ...prev, book, lastOrderbookAt: now })
    })
    es.addEventListener('trade', e => {
      const t = parseTick(readEvent(e), market, symbol)
      if (!t) return
      const now = Date.now()
      const time = tradeMillis(t.timestamp)
      update(prev => time != null && time < (tradeMillis(prev.ticks[0]?.timestamp) ?? 0)
        ? prev : { ...prev, ticks: [t, ...prev.ticks].slice(0, 60), lastTickAt: now })
    })
    es.onerror = () => {
      const state = es.readyState === EventSource.CLOSED ? 'unavailable' : 'reconnecting'
      update(prev => ({ ...prev, state }))
    }
    return () => {
      controller.abort()
      es.close()
    }
  }, [key, market, symbol])
  return data.key === key ? data : empty(key)
}
