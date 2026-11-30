import { describe, expect, it } from 'vitest'
import {
  filterByFunding,
  fundingOf,
  isRealMode,
  MODE_DETAIL_LABEL,
  MODE_SHORT_LABEL,
  splitByFunding,
  summarizeFundingCapital,
} from './botFunding'
import type { BotMode } from '../api/autotrade'
import type { Market } from '../api/types'

describe('botFunding helpers (MT-28)', () => {
  const sample: { id: string; mode: BotMode; market: Market; capital: number; enabled: boolean }[] = [
    { id: 'b1', mode: 'live', market: 'KR', capital: 2_000_000, enabled: true },
    { id: 'b2', mode: 'semi', market: 'US', capital: 1_500, enabled: false },
    { id: 'b3', mode: 'paper', market: 'KR', capital: 5_000_000, enabled: true },
    { id: 'b4', mode: 'paper', market: 'US', capital: 3_000, enabled: true },
  ]

  it('classifies live and semi as real money and paper as virtual money', () => {
    expect(isRealMode('live')).toBe(true)
    expect(isRealMode('semi')).toBe(true)
    expect(isRealMode('paper')).toBe(false)

    expect(fundingOf('live')).toBe('real')
    expect(fundingOf('semi')).toBe('real')
    expect(fundingOf('paper')).toBe('virtual')
  })

  it('splits and filters bots cleanly by funding type', () => {
    const split = splitByFunding(sample)
    expect(split.real.map((b) => b.id)).toEqual(['b1', 'b2'])
    expect(split.virtual.map((b) => b.id)).toEqual(['b3', 'b4'])

    expect(filterByFunding(sample, 'all').map((b) => b.id)).toEqual(['b1', 'b2', 'b3', 'b4'])
    expect(filterByFunding(sample, 'real').map((b) => b.id)).toEqual(['b1', 'b2'])
    expect(filterByFunding(sample, 'virtual').map((b) => b.id)).toEqual(['b3', 'b4'])
  })

  it('summarizes KRW and USD capital separately without mixing currencies', () => {
    const split = splitByFunding(sample)
    const realSum = summarizeFundingCapital(split.real)
    expect(realSum.krw).toBe(2_000_000)
    expect(realSum.usd).toBe(1_500)
    expect(realSum.enabled).toBe(1)
    expect(realSum.text).toBe('2,000,000원 + $1,500')

    const virtualSum = summarizeFundingCapital(split.virtual)
    expect(virtualSum.krw).toBe(5_000_000)
    expect(virtualSum.usd).toBe(3_000)
    expect(virtualSum.enabled).toBe(2)
    expect(virtualSum.text).toBe('5,000,000원 + $3,000')

    const krOnly = summarizeFundingCapital([sample[0]])
    expect(krOnly.text).toBe('2,000,000원')
    expect(summarizeFundingCapital([]).text).toBe('')
  })

  it('provides unmistakable Korean labels for every mode', () => {
    expect(MODE_SHORT_LABEL.live).toContain('실거래')
    expect(MODE_SHORT_LABEL.semi).toContain('반자동')
    expect(MODE_SHORT_LABEL.paper).toContain('모의')
    expect(MODE_DETAIL_LABEL.live).toContain('실제 금액')
    expect(MODE_DETAIL_LABEL.semi).toContain('실제 금액')
    expect(MODE_DETAIL_LABEL.paper).toContain('가상 금액')
  })
})
