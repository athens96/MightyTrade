import { useEffect, useRef, useState } from 'react'
import { marketApi, type OrderBook, type Tick } from '../api/market'
import type { Market } from '../api/types'

export type StreamState = 'connecting' | 'connected' | 'reconnecting' | 'unavailable'

/** Orderbook + trade ticks: REST snapshot first, then live updates via the server's SSE relay. */
export function useRealtime(market: Market | undefined, symbol: string | undefined) {
  const [book, setBook] = useState<OrderBook | null>(null)
  const [ticks, setTicks] = useState<Tick[]>([]) // newest first
  const [state, setState] = useState<StreamState>('connecting')
  const [lastTickAt, setLastTickAt] = useState<number | null>(null)
  const [lastOrderbookAt, setLastOrderbookAt] = useState<number | null>(null)
  const streamConnectedRef = useRef(false)

  useEffect(() => {
    if (!market || !symbol) return
    let closed = false
    streamConnectedRef.current = false
    setBook(null)
    setTicks([])
    setState('connecting')
    setLastTickAt(null)
    setLastOrderbookAt(null)

    marketApi
      .orderbook(market, symbol)
      .then((r) => {
        if (closed) return
        setBook(r.orderbook)
        setTicks((prev) => (prev.length > 0 ? prev : r.trades))
        setLastOrderbookAt(Date.now())
      })
      .catch(() => {
        // Only mark unavailable if SSE hasn't already connected
        if (!closed && !streamConnectedRef.current) setState('unavailable')
      })

    const es = new EventSource(`/api/realtime/stream?${new URLSearchParams({ market, symbol })}`)
    es.addEventListener('status', (e) => {
      if (closed) return
      const next = (JSON.parse((e as MessageEvent).data).state as StreamState) ?? 'connected'
      streamConnectedRef.current = next === 'connected'
      setState(next)
    })
    es.addEventListener('orderbook', (e) => {
      if (closed) return
      setBook(JSON.parse((e as MessageEvent).data))
      setLastOrderbookAt(Date.now())
    })
    es.addEventListener('trade', (e) => {
      if (closed) return
      const t = JSON.parse((e as MessageEvent).data) as Tick
      setTicks((prev) => [t, ...prev].slice(0, 60))
      setLastTickAt(Date.now())
    })
    es.onerror = () => {
      if (closed) return
      streamConnectedRef.current = false
      // EventSource retries by itself; CLOSED means the server refused (e.g. no broker key / mock provider)
      if (es.readyState === EventSource.CLOSED) setState('unavailable')
      else setState('reconnecting')
    }
    return () => {
      closed = true
      streamConnectedRef.current = false
      es.close()
    }
  }, [market, symbol])

  return { book, ticks, state, lastTickAt, lastOrderbookAt }
}
