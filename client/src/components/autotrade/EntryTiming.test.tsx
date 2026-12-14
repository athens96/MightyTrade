import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import type { EntryTimingDay, EntryTimingLeg, EntryTimingReport } from '../../api/autotrade'
import { EntryTimingResults, supportsEntryTiming } from './EntryTiming'

const leg: EntryTimingLeg = { mean_pct: null, worst_pct: null, trades: 0, wins: 0, before_30: 0, forced: 0 }
const empty: EntryTimingReport = {
  first_decision_minutes: 15, wait_minutes: 30, flatten_minutes: 10, retention: 60,
  other_settings_days: 0, feed_configured: true, days: [],
  summary: { included_days: 0, symbol_days: 0, no_trade_days: 0, early_days: 0, better_days: 0, worse_days: 0, equal_days: 0,
    baseline: leg, delayed: leg, delta_pp: null },
}
const day: EntryTimingDay = {
  open: 1796860800, observed_at: 1796860860, close: 1796884200, date: '2026-12-10',
  status: 'collecting', expected: 1, matched: 0, symbols: ['005930'], missing: [],
  costs: { commission_pct: 0.015, tax_pct: 0.2, slippage_pct: 0.05 }, result: null,
}
const markup = (data: EntryTimingReport, enabled = true) =>
  renderToStaticMarkup(<EntryTimingResults data={data} enabled={enabled} names={{ '005930': '삼성전자' }} />)

describe('개장 30분 매수 비교', () => {
  it('국내 모의 단일·멀티 중 두 전략만 대상으로 한다', () => {
    const bot = { market: 'KR', mode: 'paper', kind: 'single', strategy: 'red_to_green' } as const
    expect(supportsEntryTiming(bot)).toBe(true)
    expect(supportsEntryTiming({ ...bot, kind: 'multi_daytrade', strategy: 'vwap_pullback' })).toBe(true)
    expect(supportsEntryTiming({ ...bot, kind: 'scalp' })).toBe(false)
    expect(supportsEntryTiming({ ...bot, market: 'US' })).toBe(false)
    expect(supportsEntryTiming({ ...bot, mode: 'semi' })).toBe(false)
    expect(supportsEntryTiming({ ...bot, mode: 'live' })).toBe(false)
    expect(supportsEntryTiming({ ...bot, strategy: 'orb_breakout' })).toBe(false)
  })
  it('기록 없음과 모의 중지, 시세 미연결을 구분한다', () => {
    expect(markup(empty)).toContain('개장 후 15분')
    expect(markup(empty, false)).toContain('모의 봇이 꺼져')
    expect(markup({ ...empty, feed_configured: false })).toContain('시세 연결')
    expect(markup(empty)).not.toContain('0.0000%')
  })
  it('결과가 없는 날에 0% 수익을 표시하지 않고 누락 사유와 늦은 개장을 알려준다', () => {
    const live = markup({ ...empty, days: [{ ...day, open: day.open + 3600, observed_at: day.observed_at + 3600 }] })
    expect(live).toContain('10:30')
    expect(live).toContain('장 마감 후')
    const missing = markup({ ...empty, days: [{ ...day, status: 'incomplete', missing: [{ symbol: '005930', reason: 'missing' }] }] })
    expect(missing).toContain('삼성전자')
    expect(missing).toContain('5분봉 누락')
    expect(missing).not.toContain('0.0000%')
    expect(markup({ ...empty, days: [{ ...day, status: 'late' }] })).toContain('늦게 시작')
    expect(markup({ ...empty, days: [{ ...day, status: 'no_candidates' }] })).toContain('후보 없음')
    expect(markup({ ...empty, days: [{ ...day, status: 'processing' }] })).toContain('계산 중')
  })
  it('두 방식이 모두 손실이면 개선 폭을 수익으로 오인하지 않게 한다', () => {
    const summary = { ...empty.summary, included_days: 1, symbol_days: 1, better_days: 1, early_days: 1,
      baseline: { ...leg, trades: 2, before_30: 1, mean_pct: -0.0376, worst_pct: -0.0376 },
      delayed: { ...leg, trades: 1, mean_pct: -0.019, worst_pct: -0.019 }, delta_pp: 0.0186 }
    const html = markup({ ...empty, summary, days: [{ ...day, status: 'complete', matched: 1, result: summary }] })
    expect(html).toContain('첫 30분 매수 1일')
    expect(html).toContain('하루 결과')
    expect(html).toContain('두 방식 모두')
    expect(html).toContain('-0.0376%')
    expect(html).toContain('-0.0190%')
    expect(html).toContain('+0.0186%p')
    expect(html).toContain('0.015%')
    expect(html).toContain('09:30')
    expect(html).toContain('매도와 손절')
    expect(html).not.toContain('실거래 전환')
  })
  it('신호가 없던 정상 거래일은 수익률 0으로 포함한다', () => {
    const zero = { ...leg, mean_pct: 0, worst_pct: 0 }
    const summary = { ...empty.summary, included_days: 1, symbol_days: 1, no_trade_days: 1,
      equal_days: 1, baseline: zero, delayed: zero, delta_pp: 0 }
    const html = markup({ ...empty, summary, days: [{ ...day, status: 'complete', matched: 1, result: summary }] })
    expect(html).toContain('무거래 1일')
    expect(html).toContain('첫 30분에 매수한 날이 없어')
    expect(html).toContain('0.0000%p')
  })
})
