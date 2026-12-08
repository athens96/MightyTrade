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

export const TELEGRAM_REMOTE_COMMANDS: { cmd: string; desc: string }[] = [
  { cmd: '/status', desc: '전체 봇 가동·일시정지 현황과 승인 대기 건수 확인' },
  { cmd: '/profit', desc: '실제 투자(실거래·반자동) vs 가상 투자(모의) 수익 분리 조회' },
  { cmd: '/pause <봇이름>', desc: '특정 봇을 즉시 일시정지' },
  { cmd: '/stop_all', desc: '비상 전체 중지 (실거래 미체결 취소 + 글로벌 잠금)' },
  { cmd: '/approve <OTP 6자리> [봇ID]', desc: 'OTP 인증 후 반자동 대기 주문을 1클릭 승인 전송' },
]
