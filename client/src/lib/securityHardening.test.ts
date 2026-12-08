import { describe, expect, it } from 'vitest'
import { safeHttpUrl } from './researchHub'
import { buildTearsheetHtml } from './tearsheet'
import type { TearSheet } from '../api/quant'

describe('Security hardening: news URL scheme filtering and tearsheet HTML CSP', () => {
  it('blocks dangerous URL schemes (javascript:, data:, vbscript:) in research news links', () => {
    expect(safeHttpUrl('javascript:alert(document.cookie)')).toBeNull()
    expect(safeHttpUrl('  JaVaScRiPt:alert(1)  ')).toBeNull()
    expect(safeHttpUrl('data:text/html,<script>alert(1)</script>')).toBeNull()
    expect(safeHttpUrl('vbscript:msgbox(1)')).toBeNull()
    expect(safeHttpUrl('file:///etc/passwd')).toBeNull()
    expect(safeHttpUrl('not a url')).toBeNull()
    expect(safeHttpUrl('')).toBeNull()
    expect(safeHttpUrl('https://n.news.naver.com/mnews/article/001/0001')).toBe(
      'https://n.news.naver.com/mnews/article/001/0001',
    )
    expect(safeHttpUrl('http://example.com/news')).toBe('http://example.com/news')
  })

  it('embeds strict Content-Security-Policy and escapes script payloads in exported HTML tearsheet', () => {
    const emptySheet: TearSheet = {
      metrics: {
        start_equity: 100,
        final_equity: 110,
        total_return_pct: 10,
        cagr_pct: 10,
        mdd_pct: -2,
        max_dd_days: 5,
        volatility_pct: 12,
        sharpe: 1.2,
        sortino: 1.5,
        calmar: 5,
      },
      monthly_returns: { years: [], best_month: null, worst_month: null, positive_months: 0, total_months: 0 },
      top_drawdowns: [],
      rolling: { window: 0, series: [] },
      underwater: [],
    }
    const html = buildTearsheetHtml({
      title: '"><script>alert(1)</script>',
      subtitle: '<img src=x onerror=alert(2)>',
      tearsheet: emptySheet,
      generatedAt: '2026-12-08 12:00',
    })
    expect(html).toContain('http-equiv="Content-Security-Policy"')
    expect(html).toContain("default-src 'none'")
    expect(html).not.toContain('<script>')
    expect(html).not.toContain('<img ')
  })
})
