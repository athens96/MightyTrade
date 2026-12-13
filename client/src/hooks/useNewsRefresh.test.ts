import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { scheduleNewsRefresh } from './useNewsRefresh'

describe('뉴스 재조회 시각', () => {
  const reload = vi.fn()
  let tab: EventTarget & { hidden: boolean }
  let stop: () => void

  beforeEach(() => {
    vi.useFakeTimers({ now: new Date('2026-12-13T12:00:00.000Z') })
    tab = Object.assign(new EventTarget(), { hidden: false })
    vi.stubGlobal('document', tab)
    vi.stubGlobal('window', globalThis)
    reload.mockClear()
  })

  afterEach(() => {
    stop()
    vi.unstubAllGlobals()
    vi.useRealTimers()
  })

  it.each([30_000, 180_000])('시계가 2ms 늦어져도 %dms 뒤 조회를 건너뛰지 않는다', delay => {
    stop = scheduleNewsRefresh(delay, reload)
    vi.setSystemTime(Date.now() - 2)
    vi.advanceTimersByTime(delay - 1)
    expect(reload).not.toHaveBeenCalled()
    vi.advanceTimersByTime(5)
    expect(reload).toHaveBeenCalledTimes(1)
  })

  it('예정 시각에 창이 숨겨져 있으면 다시 열 때 한 번만 조회한다', () => {
    stop = scheduleNewsRefresh(30_000, reload)
    tab.hidden = true
    tab.dispatchEvent(new Event('visibilitychange'))
    vi.advanceTimersByTime(90_000)
    expect(reload).not.toHaveBeenCalled()
    tab.hidden = false
    tab.dispatchEvent(new Event('visibilitychange'))
    tab.dispatchEvent(new Event('visibilitychange'))
    expect(reload).toHaveBeenCalledTimes(1)
  })

  it('타이머가 정지된 동안 예정 시각을 넘겼다면 복귀 시 한 번만 조회한다', () => {
    stop = scheduleNewsRefresh(180_000, reload)
    vi.setSystemTime(Date.now() + 300_000)
    tab.dispatchEvent(new Event('visibilitychange'))
    vi.advanceTimersByTime(180_000)
    expect(reload).toHaveBeenCalledTimes(1)
  })

  it('예정보다 일찍 돌아오거나 다른 종목으로 전환하면 이전 조회를 실행하지 않는다', () => {
    stop = scheduleNewsRefresh(180_000, reload)
    vi.advanceTimersByTime(90_000)
    tab.dispatchEvent(new Event('visibilitychange'))
    stop()
    vi.advanceTimersByTime(180_000)
    tab.dispatchEvent(new Event('visibilitychange'))
    expect(reload).not.toHaveBeenCalled()
  })
})
