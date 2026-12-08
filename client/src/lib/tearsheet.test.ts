import { describe, expect, it } from 'vitest'
import {
  TEARSHEET_METRICS,
  buildTearsheetHtml,
  escapeHtml,
  formatTearMetric,
  monthHeatColor,
} from './tearsheet'
import type { TearSheet } from '../api/quant'

describe('MT-35 QuantStats tearsheet helpers', () => {
  it('defines easy Korean explanations for all advanced risk and capture metrics', () => {
    const keys = TEARSHEET_METRICS.map((m) => m.key)
    expect(keys).toEqual(
      expect.arrayContaining([
        'var_95_pct',
        'cvar_95_pct',
        'tail_ratio',
        'ulcer_index',
        'kelly_pct',
        'alpha_pct',
        'beta',
        'up_capture_pct',
        'down_capture_pct',
      ]),
    )
    for (const def of TEARSHEET_METRICS) {
      expect(def.help.length).toBeGreaterThan(15)
    }
  })

  it('formats metrics and computes monthly heat colors safely', () => {
    expect(formatTearMetric(-2.345, 'pctSigned')).toBe('-2.35%')
    expect(formatTearMetric(12.34, 'pctSigned')).toBe('+12.34%')
    expect(formatTearMetric(1.42, 'ratio')).toBe('1.42x')
    expect(formatTearMetric(null, 'num')).toBe('-')
    expect(monthHeatColor(null)).toBe('transparent')
    expect(monthHeatColor(6)).toContain('46, 160, 67')
    expect(monthHeatColor(-6)).toContain('229, 72, 77')
  })

  it('generates printable standalone HTML tearsheet with escaped fields', () => {
    const sample: TearSheet = {
      metrics: {
        start_equity: 10_000_000,
        final_equity: 12_500_000,
        total_return_pct: 25.0,
        cagr_pct: 12.1,
        mdd_pct: -8.5,
        max_dd_days: 42,
        volatility_pct: 14.2,
        sharpe: 1.45,
        sortino: 2.1,
        calmar: 1.42,
        var_95_pct: -1.85,
        cvar_95_pct: -2.4,
        tail_ratio: 1.32,
        ulcer_index: 2.45,
        kelly_pct: 18.5,
        alpha_pct: 4.2,
        beta: 0.72,
        up_capture_pct: 108.4,
        down_capture_pct: 61.2,
      },
      monthly_returns: {
        years: [{ year: 2024, months: [2.5, -1.2, 3.1, null, null, null, null, null, null, null, null, null], ytd_pct: 4.4 }],
        best_month: { ym: '2024-03', pct: 3.1 },
        worst_month: { ym: '2024-02', pct: -1.2 },
        positive_months: 2,
        total_months: 3,
      },
      top_drawdowns: [
        {
          rank: 1,
          start_time: 1704067200,
          start_date: '2024-01-01',
          valley_time: 1706745600,
          valley_date: '2024-02-01',
          recovery_time: 1709251200,
          recovery_date: '2024-03-01',
          recovered: true,
          depth_pct: -8.5,
          days_to_valley: 31,
          days_total: 60,
        },
      ],
      rolling: { window: 60, series: [] },
      underwater: [],
    }
    const html = buildTearsheetHtml({
      title: '삼성전자 <테스트>',
      subtitle: '2024-01-01 ~ 2024-12-31',
      tearsheet: sample,
      generatedAt: '2026-12-08 12:00',
    })
    expect(html).toContain('<!doctype html>')
    expect(html).toContain('삼성전자 &lt;테스트&gt;')
    expect(html).not.toContain('<테스트>')
    expect(html).toContain('VaR (95%)')
    expect(html).toContain('-8.50%')
    expect(html).toContain('2024-02-01')
    expect(escapeHtml('a&b"c')).toBe('a&amp;b&quot;c')
  })
})
