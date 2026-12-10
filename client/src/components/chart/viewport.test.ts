import { describe, expect, it } from 'vitest'
import { computeInitialVisibleRange } from './viewport'

describe('computeInitialVisibleRange (MT-51)', () => {
  it('returns null when there are no candles', () => {
    expect(computeInitialVisibleRange(0, { containerWidth: 900 })).toBeNull()
  })

  it('fills edge-to-edge when timeframe returns fewer bars than screen capacity (e.g. 1h / 1w)', () => {
    const r = computeInitialVisibleRange(40, { containerWidth: 900 })
    expect(r).not.toBeNull()
    expect(r!.from).toBe(-0.5)
    expect(r!.to).toBeCloseTo(40.3, 2)
  })

  it('scales visible bar count to desktop vs mobile widths when history is deep (e.g. 500 bars)', () => {
    const desktop = computeInitialVisibleRange(500, { containerWidth: 900 })!
    expect(desktop.from).toBe(379.5) // latest 120 bars
    expect(desktop.to).toBeCloseTo(501.9, 2)

    const wide = computeInitialVisibleRange(500, { containerWidth: 1600 })!
    expect(wide.from).toBe(349.5) // capped at 150 bars

    const mobile = computeInitialVisibleRange(500, { containerWidth: 360 })!
    expect(mobile.from).toBe(444.5) // floored at 55 bars for readable mobile candles
    expect(mobile.to).toBeCloseTo(500.6, 2)
  })

  it('honors explicit visibleFrom for backtest charts while preserving edge-to-edge fit', () => {
    const r = computeInitialVisibleRange(300, { containerWidth: 900, visibleFrom: 60 })!
    expect(r.from).toBe(59.5)
    expect(r.to).toBe(302)
  })
})
