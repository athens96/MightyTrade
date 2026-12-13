import { describe, expect, it } from 'vitest'
import {
  earningsDdayBadge,
  formatRatio,
  formatSignedPct,
  isWithinEarningsWindow,
  macroTone,
  macroMovement,
  researchTime,
  sourceName,
  safeHttpUrl,
  flowSum,
} from './researchHub'

describe('MT-37 Research Hub helpers', () => {
  it('keeps incomplete investor-flow totals separate from a true net zero', () => {
    const rows = [
      { date: '2026-12-11', individual: 23, foreigner: null, institution: -23, foreign_holding_pct: null },
      { date: '2026-12-10', individual: -23, foreigner: 3, institution: 20, foreign_holding_pct: null },
    ]
    expect(flowSum(rows, 'individual', 2)).toBe(0)
    expect(flowSum(rows, 'foreigner', 2)).toBeNull()
    expect(flowSum(rows, 'institution', 5)).toBeNull()
  })

  it('converts timestamps to Korean time and reports missing data explicitly', () => {
    expect(researchTime('2026-12-31T20:12:30Z')).toBe('2027.01.01 05:12')
    expect(researchTime('2027-01-01T05:12:30+09:00')).toBe('2027.01.01 05:12')
    expect(researchTime('202612312012')).toBe('시각 미확인')
    expect(researchTime('invalid')).toBe('시각 미확인')
    expect(sourceName('mock')).toBe('모의 자료')
    expect(sourceName('__proto__')).toBe('출처 미확인')
    expect(safeHttpUrl('https://news.test@unrelated.test')).toBeNull()
  })

  it('uses basis points for rate changes and no zero for a missing previous quote', () => {
    const rate = { id: 'us10y', value: 4.1, symbol: '^TNX', name: '10년물', unit: '%', help: '', change_pct: 2.5 }
    expect(macroMovement({ ...rate, change_bp: 10 })).toBe('+10.0bp')
    expect(macroMovement(rate)).toBe('-')
    expect(macroMovement({ ...rate, id: 'vix' })).toBe('+2.5%')
  })
  it('classifies macro temperature tones cleanly', () => {
    expect(macroTone('calm')).toBe('pass')
    expect(macroTone('neutral')).toBe('pass')
    expect(macroTone('caution')).toBe('caution')
    expect(macroTone('fear')).toBe('fail')
    expect(macroTone('unknown')).toBe('muted')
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
