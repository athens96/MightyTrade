import { describe, expect, it } from 'vitest'
import {
  earningsDdayBadge,
  formatRatio,
  formatSignedPct,
  isWithinEarningsWindow,
  macroTone,
} from './researchHub'

describe('MT-37 Research Hub helpers', () => {
  it('classifies macro temperature tones cleanly', () => {
    expect(macroTone('calm')).toBe('pass')
    expect(macroTone('neutral')).toBe('pass')
    expect(macroTone('caution')).toBe('caution')
    expect(macroTone('fear')).toBe('fail')
  })

  it('produces earnings D-day warning badges and avoidance window checks', () => {
    expect(earningsDdayBadge(0, '2026-12-08').tone).toBe('danger')
    expect(earningsDdayBadge(0, '2026-12-08').text).toContain('D-Day')
    expect(earningsDdayBadge(2, '2026-12-10').tone).toBe('danger')
    expect(earningsDdayBadge(7, '2026-12-15').tone).toBe('warn')
    expect(earningsDdayBadge(25, '2027-01-02').tone).toBe('info')
    expect(earningsDdayBadge(null, null).tone).toBe('muted')

    expect(isWithinEarningsWindow(2, 3)).toBe(true)
    expect(isWithinEarningsWindow(-3, 3)).toBe(true)
    expect(isWithinEarningsWindow(4, 3)).toBe(false)
    expect(isWithinEarningsWindow(0, 0)).toBe(false)
  })

  it('formats financial ratios and signed growth percentages', () => {
    expect(formatRatio(15.24, '배')).toBe('15.2배')
    expect(formatRatio(null, '%')).toBe('-')
    expect(formatSignedPct(21.34)).toBe('+21.3%')
    expect(formatSignedPct(-4.56)).toBe('-4.6%')
  })
})
