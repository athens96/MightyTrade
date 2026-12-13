import { useEffect, useRef } from 'react'

/** Also check on returning from a background tab, where timers can be suspended. */
export function useDeadline(at: number | null | undefined, expire: () => void) {
  const callback = useRef(expire)
  callback.current = expire
  useEffect(() => {
    if (at == null) return
    let timer: number | undefined
    function check() {
      window.clearTimeout(timer)
      const ms = (at ?? 0) - Date.now()
      if (Number.isFinite(ms) && ms > 0) timer = window.setTimeout(check, Math.min(ms, 2_147_483_647))
      else callback.current()
    }
    check()
    document.addEventListener('visibilitychange', check)
    return () => {
      window.clearTimeout(timer)
      document.removeEventListener('visibilitychange', check)
    }
  }, [at])
}
