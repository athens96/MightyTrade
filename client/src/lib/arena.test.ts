import { describe, expect, it } from 'vitest'
import {
  buildArenaBotPrefill,
  defaultOverlayIds,
  filterArenaRows,
  gradeClass,
  sortArenaRows,
} from './arena'
import type { ArenaResult, ArenaRow, Metrics } from '../api/quant'

const mkMetrics = (sharpe: number, ret: number, mdd: number): Metrics => ({
  start_equity: 10_000_000,
  final_equity: 10_000_000 * (1 + ret / 100),
  total_return_pct: ret,
  cagr_pct: ret / 3,
  mdd_pct: mdd,
  max_dd_days: 30,
  volatility_pct: 15,
  sharpe,
  sortino: sharpe * 1.3,
  calmar: 1.2,
  trades: 12,
  win_rate_pct: 58,
  profit_factor: 1.6,
})

const SAMPLE_ROWS: ArenaRow[] = [
  {
    rank: 1,
    strategy: 'ma_cross',
    name: '이동평균 교차',
    category: 'swing',
    timeframe: '1d',
    theory: '추세 추종',
    summary: '이평 골든크로스',
    params: { fast: 20, slow: 60 },
    metrics: mkMetrics(1.4, 42, -12),
    risk_audit: { verdict: 'PASS', grade: 'KEEP', grade_label: '통과 (KEEP)', passed: 6, warned: 0, failed: 0, summary: '통과' },
    curve: [{ time: 1, date: '2024-01-01', return_pct: 0 }, { time: 2, date: '2024-12-31', return_pct: 42 }],
    error: null,
  },
  {
    rank: 2,
    strategy: 'vwap_pullback',
    name: 'VWAP 눌림목',
    category: 'daytrade',
    timeframe: '5m',
    theory: '장중 단타',
    summary: '분봉 눌림목',
    params: { pullback_pct: 0.4 },
    metrics: mkMetrics(1.8, 18, -5),
    risk_audit: { verdict: 'CAUTION', grade: 'CAUTION', grade_label: '주의', passed: 4, warned: 2, failed: 0, summary: '주의' },
    curve: [{ time: 1, date: '2024-11-01', return_pct: 0 }, { time: 2, date: '2024-12-31', return_pct: 18 }],
    error: null,
  },
  {
    rank: 3,
    strategy: 'rsi2',
    name: 'RSI(2) 평균회귀',
    category: 'swing',
    timeframe: '1d',
    theory: '평균 회귀',
    summary: '과매도 반등',
    params: { rsi_buy: 10 },
    metrics: mkMetrics(0.6, 55, -22),
    risk_audit: { verdict: 'FAIL', grade: 'KILL', grade_label: '탈락 (KILL)', passed: 3, warned: 1, failed: 2, summary: '탈락' },
    curve: [{ time: 1, date: '2024-01-01', return_pct: 0 }, { time: 2, date: '2024-12-31', return_pct: 55 }],
    error: null,
  },
]

describe('MT-36 Strategy Arena helpers', () => {
  it('filters by category, timeframe, and 6-Gate PASS verdict', () => {
    expect(filterArenaRows(SAMPLE_ROWS, 'all')).toHaveLength(3)
    expect(filterArenaRows(SAMPLE_ROWS, 'swing').map((r) => r.strategy)).toEqual(['ma_cross', 'rsi2'])
    expect(filterArenaRows(SAMPLE_ROWS, 'daytrade').map((r) => r.strategy)).toEqual(['vwap_pullback'])
    expect(filterArenaRows(SAMPLE_ROWS, 'daily').map((r) => r.strategy)).toEqual(['ma_cross', 'rsi2'])
    expect(filterArenaRows(SAMPLE_ROWS, 'keep').map((r) => r.strategy)).toEqual(['ma_cross'])
  })

  it('sorts leaderboard columns accurately and picks daily strategies for overlay chart', () => {
    expect(sortArenaRows(SAMPLE_ROWS, 'total_return_pct').map((r) => r.strategy)).toEqual([
      'rsi2',
      'ma_cross',
      'vwap_pullback',
    ])
    expect(sortArenaRows(SAMPLE_ROWS, 'mdd_pct').map((r) => r.strategy)).toEqual([
      'vwap_pullback',
      'ma_cross',
      'rsi2',
    ])
    expect(defaultOverlayIds(SAMPLE_ROWS, 4)).toEqual(['ma_cross', 'rsi2'])
    expect(gradeClass('PASS')).toBe('pass')
    expect(gradeClass('CAUTION')).toBe('caution')
    expect(gradeClass('FAIL')).toBe('fail')
  })

  it('builds safe bot prefill payload from an arena row', () => {
    const mockRes: ArenaResult = {
      market: 'KR',
      symbol: '005930',
      category: 'all',
      period_code: '5y',
      period: { start: 1, end: 2 },
      capital: 10_000_000,
      currency: 'KRW',
      risk: { stop_loss_pct: 5, take_profit_pct: 12, trailing_stop_pct: 0 },
      elapsed_sec: 0.2,
      total: 3,
      completed: 3,
      failed_runs: 0,
      summary: { keep: 1, caution: 1, kill: 1 },
      sort_by: 'sharpe',
      benchmark: mkMetrics(0.9, 25, -18),
      benchmark_curve: [],
      items: SAMPLE_ROWS,
    }
    const prefill = buildArenaBotPrefill(mockRes, SAMPLE_ROWS[0])
    expect(prefill).toEqual({
      market: 'KR',
      symbol: '005930',
      strategy: 'ma_cross',
      params: { fast: 20, slow: 60 },
      risk: { stop_loss_pct: 5, take_profit_pct: 12, trailing_stop_pct: 0 },
      market_timing: undefined,
    })
  })
})
