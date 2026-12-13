import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { useNavigate } from 'react-router-dom'
import { transactAlerts } from '../lib/alertStorage'
import { alertAccountKey, detectCrossings, formatAlertPrice, type AlertChange, type Observations, type PriceAlert } from '../lib/priceAlerts'
import { deskPath } from '../lib/marketDesk'
import { sourceName } from '../lib/researchHub'
import { useDeadline } from '../hooks/useDeadline'
import { useMarketData } from './MarketDataContext'

interface AlertValue {
  ready: boolean
  error: string
  items: PriceAlert[]
  notices: PriceAlert[]
  dismiss: (id: string) => void
  apply: (change: AlertChange) => Promise<string>
}

const Context = createContext<AlertValue | null>(null)
const storageError = '이 브라우저의 알림 저장 공간을 열 수 없어 가격 확인을 중지했습니다.'

export function PriceAlertProvider({ userId, children }: { userId: string | undefined; children: ReactNode }) {
  const feed = useMarketData()
  const owner = userId ? alertAccountKey(userId) : null
  const [items, setItems] = useState<PriceAlert[]>([])
  const [ready, setReady] = useState(false)
  const [error, setError] = useState('')
  const [notices, setNotices] = useState<PriceAlert[]>([])
  const previous = useRef<Observations>(new Map())
  const resumeAt = useRef(0)
  const channel = useRef<BroadcastChannel | null>(null)
  const epoch = useRef(0)
  const queue = useRef(Promise.resolve())

  const apply = useCallback((change: AlertChange) => {
    const version = epoch.current
    const task = queue.current.then(async () => {
      if (!owner || version !== epoch.current) return '로그인 정보를 다시 확인하세요.'
      try {
        const result = await transactAlerts(owner, change)
        if (version !== epoch.current) return ''
        setItems(result.items)
        setReady(true)
        setError('')
        if (result.fired.length && !document.hidden) setNotices(old => [...old, ...result.fired].slice(-3))
        if (result.changed) channel.current?.postMessage('updated')
        return result.error
      } catch {
        if (version === epoch.current) {
          setError(storageError)
          setReady(false)
          previous.current = new Map()
        }
        return storageError
      }
    })
    queue.current = task.then(() => undefined)
    return task
  }, [owner])

  useEffect(() => {
    if (!owner) return
    const reload = () => { void apply({ kind: 'read' }) }
    const onVisibility = () => {
      previous.current = new Map()
      resumeAt.current = Date.now()
      if (!document.hidden) reload()
    }
    const onPageShow = (e: PageTransitionEvent) => { if (e.persisted) onVisibility() }
    if (typeof BroadcastChannel !== 'undefined') {
      try {
        channel.current = new BroadcastChannel(owner)
        channel.current.onmessage = reload
      } catch { /* Reload on focus if the browser blocks channels. */ }
    }
    document.addEventListener('visibilitychange', onVisibility)
    window.addEventListener('pageshow', onPageShow)
    window.addEventListener('focus', reload)
    reload()
    return () => {
      epoch.current++
      document.removeEventListener('visibilitychange', onVisibility)
      window.removeEventListener('pageshow', onPageShow)
      window.removeEventListener('focus', reload)
      channel.current?.close()
      channel.current = null
    }
  }, [owner, apply])

  useEffect(() => { previous.current = new Map() }, [feed.brokerRevision])
  useEffect(() => {
    if (!ready || !items.length || document.hidden || !feed.refreshMs) {
      previous.current = new Map()
      return
    }
    const next = detectCrossings(items, previous.current, feed, Date.now(), resumeAt.current)
    previous.current = next.observations
    if (next.matches.length) void apply({ kind: 'hit', matches: next.matches })
  }, [items, ready, feed, apply])

  const dismiss = useCallback((id: string) => setNotices(prev => prev.filter(n => n.id !== id)), [])
  const value = useMemo(() => ({ ready, error, items, notices, apply, dismiss }), [ready, error, items, notices, apply, dismiss])
  return <Context.Provider value={value}>{children}</Context.Provider>
}

export function usePriceAlerts() {
  const value = useContext(Context)
  if (!value) throw new Error('PriceAlertProvider가 필요합니다.')
  return value
}

function AlertToast({ rule }: { rule: PriceAlert }) {
  const { dismiss } = usePriceAlerts()
  const feed = useMarketData()
  const navigate = useNavigate()
  const [deadline] = useState(() => Date.now() + 12000)
  useDeadline(deadline, () => dismiss(rule.id))
  if (!rule.hit) return null
  const { market, symbol } = rule
  const stock = feed.watchlist.find(s => s.market === market && s.symbol === symbol)
  const open = () => {
    dismiss(rule.id)
    feed.setActiveMarket(market)
    feed.setSelectedForMarket(market, stock ?? { market, symbol, name: symbol })
    navigate(deskPath('tools'), { state: { showPriceHistory: rule.id } })
  }
  const fmt = (v: number) => formatAlertPrice(market, v)
  return (
    <div className="toast price-toast">
      <div><strong>{stock?.name || symbol} · {sourceName(rule.source)}</strong>
        <div>{fmt(rule.target)} {rule.direction === 'up' ? '이상' : '이하'} 도달 · {fmt(rule.hit.price)}</div>
      </div>
      <button type="button" className="link" onClick={open}>기록 보기</button>
      <button type="button" className="link" aria-label="가격 알림 닫기" onClick={() => dismiss(rule.id)}>닫기</button>
    </div>
  )
}

export function PriceAlertToasts() {
  const { notices } = usePriceAlerts()
  return notices.map(rule => <AlertToast key={rule.id} rule={rule} />)
}
