import type { RoiStep } from '../api/quant'
import type { GuardRules } from '../api/autotrade'

export interface RoiPreset {
  id: string
  label: string
  description: string
  steps: RoiStep[]
}

/** Freqtrade 스타일 시간별 목표 익절 곡선(Minimal ROI) 프리셋. */
export const ROI_PRESETS: RoiPreset[] = [
  {
    id: 'off',
    label: '사용 안 함',
    description: '시간 경과에 따른 자동 목표 익절을 쓰지 않습니다.',
    steps: [],
  },
  {
    id: 'daytrade_fast',
    label: '단타 회전형 (3% → 1.5% → 0.5%)',
    description: '진입 직후 +3% 익절, 2시간 뒤 +1.5%, 4시간 뒤 +0.5% 본절 탈출로 자금을 빠르게 회전시킵니다.',
    steps: [
      { minutes: 0, target_pct: 3.0 },
      { minutes: 120, target_pct: 1.5 },
      { minutes: 240, target_pct: 0.5 },
    ],
  },
  {
    id: 'swing_decay',
    label: '스윙 점진형 (10% → 5% → 1.5%)',
    description: '초기 +10% 노림 → 7일 후 +5% → 20일 후 +1.5%로 장기 횡보 시 깔끔하게 수익을 챙깁니다.',
    steps: [
      { minutes: 0, target_pct: 10.0 },
      { minutes: 10080, target_pct: 5.0 },
      { minutes: 28800, target_pct: 1.5 },
    ],
  },
]

export function normalizeRoiSteps(steps: RoiStep[]): RoiStep[] {
  const map = new Map<number, number>()
  for (const s of steps) {
    if (!Number.isFinite(s.minutes) || !Number.isFinite(s.target_pct)) continue
    const mins = Math.max(0, Math.min(432_000, Math.round(s.minutes)))
    const pct = Math.max(-50, Math.min(200, Number(s.target_pct.toFixed(2))))
    map.set(mins, pct)
  }
  return [...map.entries()]
    .sort((a, b) => a[0] - b[0])
    .slice(0, 10)
    .map(([minutes, target_pct]) => ({ minutes, target_pct }))
}

export function resolveRoiTarget(steps: RoiStep[], elapsedMinutes: number): number | null {
  const sorted = normalizeRoiSteps(steps)
  let active: number | null = null
  for (const s of sorted) {
    if (s.minutes <= elapsedMinutes) active = s.target_pct
    else break
  }
  return active
}

export function formatMinutesKorean(minutes: number): string {
  if (minutes === 0) return '진입 직후'
  if (minutes % 1440 === 0) return `${minutes / 1440}일 후`
  if (minutes % 60 === 0) return `${minutes / 60}시간 후`
  return `${minutes}분 후`
}

export function summarizeGuardLayers(g?: GuardRules): string[] {
  if (!g) return []
  const items: string[] = []
  if ((g.max_drawdown_pct ?? 0) > 0) items.push(`최대낙폭 -${g.max_drawdown_pct}%`)
  if ((g.max_consecutive_losses ?? 0) > 0) items.push(`${g.max_consecutive_losses}연패 정지`)
  if ((g.avoid_earnings_days ?? 0) > 0) items.push(`실적 ±${g.avoid_earnings_days}일 회피`)
  if ((g.stoploss_window_hours ?? 0) > 0 && (g.stoploss_limit_count ?? 0) > 0) {
    items.push(`${g.stoploss_window_hours}h 내 ${g.stoploss_limit_count}손실 시 ${g.stoploss_lock_hours || 6}h 휴식`)
  }
  if ((g.symbol_cooldown_hours ?? 0) > 0) items.push(`종목 쿨다운 ${g.symbol_cooldown_hours}h`)
  if ((g.low_profit_min_trades ?? 0) > 0) {
    items.push(`최근 ${g.low_profit_min_trades}회 평균 ${g.low_profit_min_pct ?? 0}% 미만 시 휴식`)
  }
  return items
}

export interface GuardPreset {
  id: string
  label: string
  description: string
  values: Pick<
    GuardRules,
    | 'avoid_earnings_days'
    | 'stoploss_window_hours'
    | 'stoploss_limit_count'
    | 'stoploss_lock_hours'
    | 'symbol_cooldown_hours'
    | 'low_profit_min_trades'
    | 'low_profit_min_pct'
    | 'low_profit_lock_hours'
  >
}

/** 초보자도 한 번에 적용할 수 있는 다층 보호막 원클릭 프리셋. */
export const GUARD_PRESETS: GuardPreset[] = [
  {
    id: 'balanced',
    label: '🛡️ 안정형 (추천)',
    description: '실적 ±2일 회피 · 24시간 내 3회 손절 시 12시간 휴식 · 손절 종목 6시간 쿨다운 · 최근 4회 평균 -1.5% 미만 시 24시간 휴식',
    values: {
      avoid_earnings_days: 2,
      stoploss_window_hours: 24,
      stoploss_limit_count: 3,
      stoploss_lock_hours: 12,
      symbol_cooldown_hours: 6,
      low_profit_min_trades: 4,
      low_profit_min_pct: -1.5,
      low_profit_lock_hours: 24,
    },
  },
  {
    id: 'daytrade_defense',
    label: '⚡ 단타 집중 방어',
    description: '실적 ±1일 회피 · 6시간 내 2회 손절 시 4시간 휴식 · 손절 종목 3시간 쿨다운 · 최근 5회 평균 -1% 미만 시 6시간 휴식',
    values: {
      avoid_earnings_days: 1,
      stoploss_window_hours: 6,
      stoploss_limit_count: 2,
      stoploss_lock_hours: 4,
      symbol_cooldown_hours: 3,
      low_profit_min_trades: 5,
      low_profit_min_pct: -1.0,
      low_profit_lock_hours: 6,
    },
  },
  {
    id: 'multilayer_off',
    label: '다층 보호 끄기',
    description: '실적 회피·단기 손절·종목 쿨다운·저수익 자동 휴식 설정을 모두 0으로 초기화합니다.',
    values: {
      avoid_earnings_days: 0,
      stoploss_window_hours: 0,
      stoploss_limit_count: 0,
      stoploss_lock_hours: 0,
      symbol_cooldown_hours: 0,
      low_profit_min_trades: 0,
      low_profit_min_pct: 0,
      low_profit_lock_hours: 0,
    },
  },
]

export interface GuardDiagnosis {
  active: string[]
  warnings: string[]
}

/**
 * 현재 입력된 보호막 설정 중 실제로 작동하는 항목 요약과
 * 일부 연동 칸만 채워져 조용히 꺼져 있는 설정에 대한 쉬운 한글 경고를 반환합니다.
 */
export function diagnoseGuardConfig(g?: GuardRules): GuardDiagnosis {
  if (!g) return { active: [], warnings: [] }
  const active: string[] = []
  const warnings: string[] = []

  if ((g.max_drawdown_pct ?? 0) > 0) active.push(`최대낙폭 -${g.max_drawdown_pct}% 정지`)
  if ((g.max_consecutive_losses ?? 0) > 0) active.push(`${g.max_consecutive_losses}연패 정지`)
  if ((g.cooldown_days ?? 0) > 0) active.push(`손절 후 ${g.cooldown_days}일 휴식`)
  if ((g.daily_loss_limit_pct ?? 0) > 0) active.push(`일일 손실 -${g.daily_loss_limit_pct}% 매수 중단`)
  if ((g.avoid_earnings_days ?? 0) > 0) active.push(`실적 ±${g.avoid_earnings_days}일 진입 회피`)
  if ((g.symbol_cooldown_hours ?? 0) > 0) active.push(`손절 종목 ${g.symbol_cooldown_hours}시간 쿨다운`)

  const slWin = g.stoploss_window_hours ?? 0
  const slLim = g.stoploss_limit_count ?? 0
  const slLock = g.stoploss_lock_hours ?? 0
  if (slWin > 0 && slLim > 0 && slLock > 0) {
    active.push(`단기 손절: ${slWin}시간 내 ${slLim}회 손실 → ${slLock}시간 휴식`)
  } else if (slWin > 0 || slLim > 0 || slLock > 0) {
    const missing: string[] = []
    if (slWin <= 0) missing.push('단기 손절 감시창(시간)')
    if (slLim <= 0) missing.push('단기 손절 한도(회)')
    if (slLock <= 0) missing.push('단기 휴식 시간(시간)')
    warnings.push(
      `단기 손절 보호막이 아직 미완성입니다 — ${missing.join(', ')}도 1 이상 입력해야 자동 휴식이 작동합니다.`,
    )
  }

  const lpTrades = g.low_profit_min_trades ?? 0
  const lpLock = g.low_profit_lock_hours ?? 0
  const lpPct = g.low_profit_min_pct ?? 0
  if (lpTrades > 0 && lpLock > 0) {
    active.push(`저수익 휴식: 최근 ${lpTrades}회 평균 ${lpPct}% 미만 → ${lpLock}시간 휴식`)
  } else if (lpTrades > 0 || lpLock > 0) {
    const missing = lpTrades <= 0 ? '저수익 감시 매매수(회)' : '저수익 휴식 시간(시간)'
    warnings.push(
      `저수익 구간 보호막이 아직 미완성입니다 — ${missing}도 1 이상 입력해야 자동 휴식이 작동합니다.`,
    )
  }

  return { active, warnings }
}

export const TELEGRAM_REMOTE_COMMANDS: { cmd: string; desc: string }[] = [
  { cmd: '/status', desc: '전체 봇 가동·일시정지 현황과 승인 대기 건수 확인' },
  { cmd: '/profit', desc: '실제 투자(실거래·반자동) vs 가상 투자(모의) 수익 분리 조회' },
  { cmd: '/pause <봇이름>', desc: '특정 봇을 즉시 일시정지' },
  { cmd: '/stop_all', desc: '비상 전체 중지 (실거래 미체결 취소 + 글로벌 잠금)' },
  { cmd: '/approve <OTP 6자리> [봇ID]', desc: 'OTP 인증 후 반자동 대기 주문을 1클릭 승인 전송' },
]
