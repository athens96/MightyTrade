import { useEffect, useState } from 'react'
import { marketApi, type BookSnapshot, type OrderBook, type Tick } from '../api/market'
import type { Market } from '../api/types'
import { parseBook, parseSnapshot, parseTick, tradeMillis } from '../lib/marketStream'

export type StreamState = 'connecting' | 'connected' | 'reconnecting' | 'unavailable'

export type RealtimeData = ReturnType<typeof useRealtime>

interface WireData {
  key: string
  book: OrderBook | null
  ticks: Tick[]
  state: StreamState
  lastTickAt: number | null
  lastOrderbookAt: number | null
  bookSource: BookSnapshot['provider'] | null
  bookError: boolean
  refreshing: boolean
}

function empty(key: string): WireData {
  return { key, book: null, ticks: [], state: 'connecting', lastTickAt: null, lastOrderbookAt: null,
    bookSource: null, bookError: false, refreshing: true }
}

function readEvent(event: MessageEvent): unknown {
  try { return JSON.parse(event.data) } catch { return null }
}

export function useRealtime(market: Market | undefined, symbol: string | undefined, brokerRevision: number) {
  const key = [brokerRevision, market, symbol].join(':')
  const [data, setData] = useState(() => empty(key))
  const [revision, setRevision] = useState(0)

  useEffect(() => {
    setData(empty(key))
    if (!market || !symbol) return
    const controller = new AbortController()
    const { signal } = controller
    const update = (fn: (prev: WireData) => WireData) => {
      if (!signal.aborted) setData(prev => prev.key === key ? fn(prev) : prev)
    }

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
        ? prev : { ...prev, book, lastOrderbookAt: now, bookError: false,
          bookSource: prev.bookSource === 'mock' ? null : prev.bookSource })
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

  // Refresh the snapshot independently so requests do not reconnect the stream or reset the ticket.
  useEffect(() => {
    if (!market || !symbol) return
    const controller = new AbortController()
    const { signal } = controller
    const started = Date.now()
    setData(prev => prev.key === key ? { ...prev, refreshing: true, bookError: false } : prev)
    marketApi.orderbook(market, symbol, signal).then(result => {
      if (signal.aborted) return
      const snapshot = parseSnapshot(result, market, symbol)
      if (!snapshot) throw new Error('invalid_orderbook')
      const received = Date.now()
      setData(prev => {
        if (prev.key !== key) return prev
        const { book, provider, ticks } = snapshot
        const older = (prev.lastOrderbookAt ?? 0) >= started ||
          (tradeMillis(book.timestamp) ?? Infinity) < (tradeMillis(prev.book?.timestamp) ?? 0)
        return {
          ...prev, refreshing: false, bookError: false,
          book: older ? prev.book : book, lastOrderbookAt: older ? prev.lastOrderbookAt : received,
          bookSource: older && provider === 'mock' ? prev.bookSource : provider,
          ticks: prev.lastTickAt ? prev.ticks : ticks,
        }
      })
    }).catch(() => {
      if (!signal.aborted) setData(prev => prev.key !== key ? prev : { ...prev, refreshing: false,
        bookError: (prev.lastOrderbookAt ?? 0) < started })
    })
    return () => controller.abort()
  }, [key, market, symbol, revision])

  return { ...(data.key === key ? data : empty(key)), refresh: () => setRevision(n => n + 1) }
}
