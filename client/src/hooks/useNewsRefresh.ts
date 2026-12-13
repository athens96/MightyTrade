import { useEffect } from 'react'

interface Reading {
  key: string | null
  loading: boolean
  error: string
  reload: () => void
}

export function scheduleNewsRefresh(delay: number, reload: () => void) {
  const due = Date.now() + delay
  let elapsed = false
  const timer = window.setTimeout(() => {
    // A wall clock adjustment must not cancel the only scheduled refresh.
    elapsed = true
    check()
  }, delay)
  function stop() {
    window.clearTimeout(timer)
    document.removeEventListener('visibilitychange', check)
  }
  function check() {
    if (document.hidden || (!elapsed && Date.now() < due)) return
    stop()
    reload()
  }
  document.addEventListener('visibilitychange', check)
  return stop
}

/** Match the public feed lifetime. Recheck a failed feed sooner, only while visible. */
export function useNewsRefresh({ key, loading, error, reload }: Reading, retry: boolean) {
  useEffect(() => {
    if (!key || loading) return
    const delay = retry || error ? 30_000 : 180_000
    return scheduleNewsRefresh(delay, reload)
  }, [key, loading, error, reload, retry])
}
