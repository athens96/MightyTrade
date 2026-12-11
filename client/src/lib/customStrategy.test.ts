import { describe, expect, it } from 'vitest'
import { defaultOperandFor, describeOperandKo, summarizeCustomStrategyKo } from './customStrategy'

describe('customStrategy helpers', () => {
  it('formats Korean descriptions for indicators, multipliers, and constants', () => {
    expect(describeOperandKo({ kind: 'sma', period: 20 })).toBe('20일 이평선')
    expect(describeOperandKo({ kind: 'vol_sma', period: 20, mult: 1.5 })).toBe('20일 평균거래량×1.5')
    expect(describeOperandKo({ kind: 'bb_lower', period: 20, mult: 2.0 })).toBe('볼린저 하단(20, 2.0σ)')
    expect(describeOperandKo({ kind: 'const', value: 30 })).toBe('30')
  })

  it('summarizes entry/exit rules in plain Korean including empty exit fallback', () => {
    const out = summarizeCustomStrategyKo({
      name: '테스트',
      description: '',
      entry_logic: 'and',
      entry_rules: [
        { left: { kind: 'sma', period: 20 }, op: 'cross_above', right: { kind: 'sma', period: 60 } },
        { left: { kind: 'rsi', period: 14 }, op: 'lt', right: { kind: 'const', value: 65 } },
      ],
      exit_logic: 'or',
      exit_rules: [],
    })
    expect(out.entry).toBe('20일 이평선 상향 돌파 ↗ 60일 이평선 그리고 RSI(14) < 65')
    expect(out.exit).toContain('손절·익절')
  })

  it('populates default period/value/mult from catalog', () => {
    const catalog = [
      { kind: 'bb_upper' as const, label: '볼린저 상단', uses_period: true, default_period: 20, uses_value: false, uses_mult: true, default_mult: 2.0, hint: '' },
      { kind: 'const' as const, label: '고정 숫자', uses_period: false, uses_value: true, default_value: 30, uses_mult: false, hint: '' },
    ]
    expect(defaultOperandFor('bb_upper', catalog)).toEqual({ kind: 'bb_upper', period: 20, mult: 2.0 })
    expect(defaultOperandFor('const', catalog)).toEqual({ kind: 'const', value: 30 })
  })
})
