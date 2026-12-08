import type { MacroSnapshot } from '../api/market'

export interface EarningsBadge {
  tone: 'danger' | 'warn' | 'info' | 'muted'
  text: string
  help: string
}

export function macroTone(temp: MacroSnapshot['temperature']): 'pass' | 'caution' | 'fail' {
  if (temp === 'calm' || temp === 'neutral') return 'pass'
  if (temp === 'caution') return 'caution'
  return 'fail'
}

export function earningsDdayBadge(days: number | null | undefined, date: string | null | undefined): EarningsBadge {
  if (!date || days === null || days === undefined) {
    return {
      tone: 'muted',
      text: '예정일 미확인',
      help: '공개 캘린더에 아직 다음 실적발표일이 등록되지 않았습니다.',
    }
  }
  if (days < 0) {
    return {
      tone: 'muted',
      text: `${date} (D+${Math.abs(days)})`,
      help: '최근 실적발표가 지나간 종목입니다.',
    }
  }
  if (days <= 3) {
    return {
      tone: 'danger',
      text: `${date} (${days === 0 ? 'D-Day' : `D-${days}`})`,
      help: '실적발표가 3일 이내로 임박해 장 마감 후·장전 큰 갭 변동 위험이 매우 큽니다.',
    }
  }
  if (days <= 10) {
    return {
      tone: 'warn',
      text: `${date} (D-${days})`,
      help: '실적발표가 10일 이내로 다가오고 있습니다. 봇의 실적 회피 옵션을 점검하세요.',
    }
  }
  return {
    tone: 'info',
    text: `${date} (D-${days})`,
    help: '다음 실적발표일까지 아직 여유가 있습니다.',
  }
}

export function isWithinEarningsWindow(daysUntil: number | null | undefined, avoidDays: number): boolean {
  if (avoidDays <= 0 || daysUntil === null || daysUntil === undefined) return false
  return Math.abs(daysUntil) <= avoidDays
}

export function formatRatio(val: number | null | undefined, suffix = ''): string {
  if (val === null || val === undefined || !Number.isFinite(val)) return '-'
  return `${val.toFixed(1)}${suffix}`
}

export function formatSignedPct(val: number | null | undefined): string {
  if (val === null || val === undefined || !Number.isFinite(val)) return '-'
  return `${val > 0 ? '+' : ''}${val.toFixed(1)}%`
}

/** 외부 리서치 뉴스 링크에서 javascript:/data: 등 위험 스킴을 차단하고 http(s) URL만 반환합니다. */
export function safeHttpUrl(raw: string | null | undefined): string | null {
  if (!raw) return null
  const trimmed = raw.trim()
  if (!trimmed) return null
  try {
    const parsed = new URL(trimmed)
    if (parsed.protocol === 'https:' || parsed.protocol === 'http:') {
      return parsed.href
    }
    return null
  } catch {
    return null
  }
}
