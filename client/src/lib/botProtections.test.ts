import { describe, expect, it } from 'vitest'
import {
  formatMinutesKorean,
  normalizeRoiSteps,
  resolveRoiTarget,
  ROI_PRESETS,
  summarizeGuardLayers,
  TELEGRAM_REMOTE_COMMANDS,
} from './botProtections'

describe('MT-38 Minimal ROI, multi-layer protections, and Telegram commands', () => {
  it('normalizes and resolves Minimal ROI steps by elapsed time', () => {
    const steps = normalizeRoiSteps([
      { minutes: 240, target_pct: 0.5 },
      { minutes: 0, target_pct: 3.0 },
      { minutes: 120, target_pct: 1.5 },
    ])
    expect(steps.map((s) => s.minutes)).toEqual([0, 120, 240])
    expect(resolveRoiTarget(steps, 30)).toBe(3.0)
    expect(resolveRoiTarget(steps, 120)).toBe(1.5)
    expect(resolveRoiTarget(steps, 300)).toBe(0.5)
    expect(resolveRoiTarget([], 60)).toBeNull()
  })

  it('formats minutes into easy Korean and summarizes multi-layer guards', () => {
    expect(formatMinutesKorean(0)).toBe('진입 직후')
    expect(formatMinutesKorean(120)).toBe('2시간 후')
    expect(formatMinutesKorean(1440)).toBe('1일 후')
    expect(formatMinutesKorean(45)).toBe('45분 후')

    const summary = summarizeGuardLayers({
      max_drawdown_pct: 10,
      avoid_earnings_days: 3,
      stoploss_window_hours: 24,
      stoploss_limit_count: 3,
      stoploss_lock_hours: 12,
      symbol_cooldown_hours: 6,
      low_profit_min_trades: 4,
      low_profit_min_pct: -1.5,
    })
    expect(summary).toHaveLength(5)
    expect(ROI_PRESETS.length).toBeGreaterThanOrEqual(3)
    expect(TELEGRAM_REMOTE_COMMANDS.map((c) => c.cmd)).toEqual(
      expect.arrayContaining(['/status', '/profit', '/stop_all']),
    )
  })
})
