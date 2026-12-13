import { useEffect } from 'react'

interface Reading {
  key: string | null
  loading: boolean
  error: string
  reload: () => void
}

/** Match the public feed lifetime. Recheck a failed feed sooner, only while visible. */
export function useNewsRefresh({ key, loading, error, reload }: Reading, retry: boolean) {
  useEffect(() => {
    if (!key || loading) return
    const delay = retry || error ? 30_000 : 180_000
    const due = Date.now() + delay
    const check = () => {
      if (!document.hidden && Date.now() >= due) reload()
    }
    const timer = window.setTimeout(check, delay)
    document.addEventListener('visibilitychange', check)
    return () => {
      window.clearTimeout(timer)
      document.removeEventListener('visibilitychange', check)
    }
  }, [key, loading, error, reload, retry])
}
