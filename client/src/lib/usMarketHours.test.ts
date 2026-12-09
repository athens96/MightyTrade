import { describe, expect, it } from 'vitest'
import { formatUsScheduleTooltip, getUsMarketHoursKst } from './usMarketHours'

describe('usMarketHours', () => {
  it('computes winter standard time (EST, UTC-5) KST 23/5 schedule', () => {
    // 2026-12-09 21:00 KST (12:00 UTC = 07:00 EST)
    const h = getUsMarketHoursKst(new Date('2026-12-09T12:00:00Z'))
    expect(h.isDst).toBe(false)
    expect(h.seasonLabel).toBe('표준시')
    expect(h.kstAheadHours).toBe(14)
    expect(h.dayMarket).toBe('11:00–18:00')
    expect(h.preMarket).toBe('18:00–23:30')
    expect(h.regularMarket).toBe('23:30–06:00')
    expect(h.afterMarket).toBe('06:00–10:00')
    expect(h.dailyBreak).toBe('10:00–11:00')
  })

  it('computes summer daylight saving time (EDT, UTC-4) KST 23/5 schedule', () => {
    // 2026-07-15 21:00 KST (12:00 UTC = 08:00 EDT)
    const h = getUsMarketHoursKst(new Date('2026-07-15T12:00:00Z'))
    expect(h.isDst).toBe(true)
    expect(h.seasonLabel).toBe('서머타임')
    expect(h.kstAheadHours).toBe(13)
    expect(h.dayMarket).toBe('10:00–17:00')
    expect(h.preMarket).toBe('17:00–22:30')
    expect(h.regularMarket).toBe('22:30–05:00')
    expect(h.afterMarket).toBe('05:00–09:00')
    expect(h.dailyBreak).toBe('09:00–10:00')
  })

  it('handles exact KST midnight (00:00) without 24:00 rollover bugs', () => {
    // 2026-12-10 00:00 KST (2026-12-09 15:00 UTC = 10:00 EST)
    const h = getUsMarketHoursKst(new Date('2026-12-09T15:00:00Z'))
    expect(h.kstAheadHours).toBe(14)
    expect(h.regularMarket).toBe('23:30–06:00')
    const tip = formatUsScheduleTooltip(new Date('2026-12-09T15:00:00Z'))
    expect(tip).toContain('데이마켓(야간): 11:00–18:00')
    expect(tip).toContain('정규장: 23:30–06:00')
  })
})
