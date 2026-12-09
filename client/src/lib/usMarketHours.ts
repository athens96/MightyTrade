/**
 * US 23/5 exchange session hours converted to KST (`Asia/Seoul`),
 * automatically adapting to US Eastern DST (EDT -04:00 vs EST -05:00).
 *
 * Official Nasdaq / NYSE Arca 23/5 schedule (effective Dec 6-7, 2026):
 * - Overnight (dayMarket): 21:00–04:00 ET (EST: 11:00–18:00 KST, EDT: 10:00–17:00 KST)
 * - Pre-Market:            04:00–09:30 ET (EST: 18:00–23:30 KST, EDT: 17:00–22:30 KST)
 * - Regular Market:        09:30–16:00 ET (EST: 23:30–06:00 KST, EDT: 22:30–05:00 KST)
 * - After-Market:          16:00–20:00 ET (EST: 06:00–10:00 KST, EDT: 05:00–09:00 KST)
 * - Daily Clearing Pause:  20:00–21:00 ET (EST: 10:00–11:00 KST, EDT: 09:00–10:00 KST)
 */

export interface UsMarketHoursKst {
  /** True during US Daylight Saving Time (EDT, 13h KST offset); false during EST (14h KST offset). */
  isDst: boolean
  /** Human-readable Korean label for current US timezone season. */
  seasonLabel: '서머타임' | '표준시'
  /** Hours KST is ahead of New York (13 in summer, 14 in winter). */
  kstAheadHours: number
  dayMarket: string
  preMarket: string
  regularMarket: string
  afterMarket: string
  dailyBreak: string
}

function tzHour(now: Date, timeZone: string): number {
  const parts = new Intl.DateTimeFormat('en-US', {
    timeZone,
    hour: '2-digit',
    hourCycle: 'h23',
  }).formatToParts(now)
  const h = Number(parts.find((p) => p.type === 'hour')?.value ?? '0')
  return ((h % 24) + 24) % 24
}

function fmtKstTime(etHour: number, etMin: number, offsetHours: number): string {
  const h = (etHour + offsetHours) % 24
  return `${String(h).padStart(2, '0')}:${String(etMin).padStart(2, '0')}`
}

export function getUsMarketHoursKst(now: Date = new Date()): UsMarketHoursKst {
  const kstAheadHours = (tzHour(now, 'Asia/Seoul') - tzHour(now, 'America/New_York') + 24) % 24
  const isDst = kstAheadHours === 13
  const range = (sh: number, sm: number, eh: number, em: number) =>
    `${fmtKstTime(sh, sm, kstAheadHours)}–${fmtKstTime(eh, em, kstAheadHours)}`
  return {
    isDst,
    seasonLabel: isDst ? '서머타임' : '표준시',
    kstAheadHours,
    dayMarket: range(21, 0, 4, 0),
    preMarket: range(4, 0, 9, 30),
    regularMarket: range(9, 30, 16, 0),
    afterMarket: range(16, 0, 20, 0),
    dailyBreak: range(20, 0, 21, 0),
  }
}

export function formatUsScheduleTooltip(now: Date = new Date()): string {
  const h = getUsMarketHoursKst(now)
  return [
    `미국 23시간 거래 (${h.seasonLabel} · KST 기준)`,
    `• 데이마켓(야간): ${h.dayMarket}`,
    `• 프리마켓: ${h.preMarket}`,
    `• 정규장: ${h.regularMarket}`,
    `• 애프터마켓: ${h.afterMarket}`,
    `• 점검 휴장: ${h.dailyBreak}`,
  ].join('\n')
}
