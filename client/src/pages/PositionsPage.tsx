import { useCallback, useEffect, useMemo } from 'react'
import { useNavigate } from 'react-router-dom'
import { accountApi } from '../api/account'
import { ApiError } from '../api/client'
import type { WatchItem } from '../api/types'
import PositionsView from '../components/account/PositionsView'
import { useMarketData } from '../context/MarketDataContext'
import { useMarketResource } from '../hooks/useMarketResource'
import { livePositions } from '../lib/livePositions'

export const POSITION_POLL_SECONDS = 20

async function loadPositions(signal: AbortSignal) {
  try {
    return { snapshot: await accountApi.positions(signal), issue: '' }
  } catch (error) {
    // Retain the old snapshot only for a temporary outage. An account change must clear it.
    if (error instanceof TypeError || (error instanceof ApiError && (error.status >= 500 || error.status === 429))) {
      throw new Error('증권사 응답이 지연되고 있습니다.')
    }
    return { snapshot: null, issue: error instanceof Error ? error.message : '실거래 내역을 조회할 수 없습니다.' }
  }
}

export default function PositionsPage() {
  const { brokerRevision } = useMarketData()
  return <PositionFeed key={brokerRevision} />
}

function PositionFeed() {
  const navigate = useNavigate()
  const { bots, refreshBots, setSelectedForMarket, setActiveMarket } = useMarketData()
  const { data, loading, error, reload } = useMarketResource('positions', loadPositions)
  const snapshot = data?.snapshot ?? null
  const rows = useMemo(() => livePositions(snapshot?.items ?? [], bots), [snapshot, bots])
  const refresh = useCallback(() => {
    reload()
    void refreshBots(true)
  }, [reload, refreshBots])

  useEffect(() => {
    if (loading || snapshot?.mock || data?.issue) return
    const timer = window.setTimeout(() => {
      if (!document.hidden) reload()
    }, POSITION_POLL_SECONDS * 1000)
    return () => window.clearTimeout(timer)
  }, [loading, snapshot, data?.issue, reload])

  useEffect(() => {
    void refreshBots()
    let timer: number | undefined
    const wake = () => {
      window.clearTimeout(timer)
      if (!document.hidden) {
        reload()
        void refreshBots()
      }
    }
    const onOrder = () => {
      window.clearTimeout(timer)
      timer = window.setTimeout(() => { if (!document.hidden) refresh() }, 750)
    }
    document.addEventListener('visibilitychange', wake)
    window.addEventListener('mt:order-event', onOrder)
    window.addEventListener('mt:order-sent', onOrder)
    return () => {
      window.clearTimeout(timer)
      document.removeEventListener('visibilitychange', wake)
      window.removeEventListener('mt:order-event', onOrder)
      window.removeEventListener('mt:order-sent', onOrder)
    }
  }, [reload, refresh, refreshBots])

  function openChart(item: WatchItem) {
    setActiveMarket(item.market)
    setSelectedForMarket(item.market, item)
    navigate('/')
  }

  return <PositionsView rows={rows} snapshot={snapshot} loading={loading} error={error || data?.issue || ''}
    onReload={refresh} onChart={openChart} pollSeconds={POSITION_POLL_SECONDS} />
}
