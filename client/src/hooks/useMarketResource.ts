import { useCallback, useEffect, useRef, useState } from 'react'

interface Snapshot<T> {
  key: string | null
  data: T | null
  error: string
  loading: boolean
}

/** A result is visible only for its own instrument. A retry may keep that instrument's last value. */
export function useMarketResource<T>(key: string | null, load: (signal: AbortSignal, publish: (partial: T) => void) => Promise<T>) {
  const [snapshot, setSnapshot] = useState<Snapshot<T>>({ key: null, data: null, error: '', loading: false })
  const completed = useRef<string | null>(null)
  const [version, setVersion] = useState(0)
  const reload = useCallback(() => setVersion(v => v + 1), [])

  useEffect(() => {
    if (key !== completed.current) completed.current = null
    if (key === null) return
    const controller = new AbortController()
    const { signal } = controller
    setSnapshot(prev => ({ key, data: key === prev.key ? prev.data : null, error: '', loading: true }))
    const publish = (data: T) => {
      // A partial update should not shrink a complete list during a refresh.
      if (!signal.aborted && key !== completed.current) setSnapshot({ key, data, error: '', loading: true })
    }
    load(signal, publish).then(data => {
      if (signal.aborted) return
      completed.current = key
      setSnapshot({ key, data, error: '', loading: false })
    }).catch((err: unknown) => {
      if (signal.aborted) return
      const message = err instanceof Error && err.message ? err.message : '자료를 불러오지 못했습니다.'
      setSnapshot(prev => ({ ...prev, error: message, loading: false }))
    })
    return () => controller.abort()
  }, [key, load, version])

  return key !== null && snapshot.key === key
    ? { ...snapshot, reload }
    : { key, data: null, error: '', loading: key !== null, reload }
}
