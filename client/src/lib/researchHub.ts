import type { FlowRecord, MacroIndicator, MacroSnapshot } from '../api/market'

export interface EarningsBadge {
  tone: 'danger' | 'warn' | 'info' | 'muted'
  text: string
  help: string
}

export function macroTone(temp: MacroSnapshot['temperature']): 'pass' | 'caution' | 'fail' | 'muted' {
  if (temp === 'calm' || temp === 'neutral') return 'pass'
  if (temp === 'caution') return 'caution'
  return temp === 'fear' ? 'fail' : 'muted'
}

const sourceNames: Record<string, string> = {
  yahoo_rss: 'Yahoo Finance RSS', google_news: 'Google 뉴스', yonhap: '연합뉴스',
  yahoo: 'Yahoo Finance', naver: '네이버 금융', 'naver+yahoo': '네이버 금융 · Yahoo Finance',
  manual: '직접 입력', cached: '이전 저장값', mock: '모의 자료', unavailable: '확인 불가',
  toss: '토스증권', kiwoom: '키움증권', sec: 'SEC EDGAR', dart: '전자공시 DART', treasury: '미 재무부', bls: '미국 노동통계국(BLS)',
}

export function sourceName(source?: string | null): string {
  return source && Object.hasOwn(sourceNames, source) ? sourceNames[source] : '출처 미확인'
}

const kstClock = new Intl.DateTimeFormat('ko-KR', {
  timeZone: 'Asia/Seoul', year: 'numeric', month: '2-digit', day: '2-digit',
  hour: '2-digit', minute: '2-digit', hourCycle: 'h23',
})

export function researchTime(value?: string | null): string {
  if (!value || !/(?:Z|[+-]\d\d:\d\d)$/i.test(value)) return '시각 미확인'
  const time = Date.parse(value)
  if (!Number.isFinite(time)) return '시각 미확인'
  const parts = Object.fromEntries(kstClock.formatToParts(time).map(p => [p.type, p.value]))
  return `${parts.year}.${parts.month}.${parts.day} ${parts.hour}:${parts.minute}`
}

export function macroMovement(ind: MacroIndicator): string {
  if (ind.id !== 'us10y') return formatSignedPct(ind.change_pct)
  const change = ind.change_bp
  if (change == null || !Number.isFinite(change)) return '-'
  return `${change > 0 ? '+' : ''}${change.toFixed(1)}bp`
}

export function earningsDdayBadge(days: number | null | undefined, date: string | null | undefined): EarningsBadge {
  if (!date || days === null || days === undefined) {
    return {
      tone: 'muted',
      text: '예정일 미확인',
      help: '공개 자료에서 다음 실적 발표일을 확인할 수 없습니다.',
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
      help: '3일 안에 실적 발표가 예정돼 있습니다. 발표 뒤에는 시초가가 전일 종가와 크게 달라질 수 있습니다.',
    }
  }
  if (days <= 10) {
    return {
      tone: 'warn',
      text: `${date} (D-${days})`,
      help: '10일 안에 실적 발표가 예정돼 있습니다. 자동매매의 실적일 보호 설정을 확인하세요.',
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

export function flowSum(rows: FlowRecord[], field: 'individual' | 'foreigner' | 'institution', days: number): number | null {
  if (days < 1 || rows.length < days) return null
  let total = 0
  for (const row of rows.slice(0, days)) {
    const value = row[field]
    if (value == null || !Number.isFinite(value)) return null
    total += value
  }
  return total
}

/** 외부 리서치 뉴스 링크에서 javascript:/data: 등 위험 스킴을 차단하고 http(s) URL만 반환합니다. */
export function safeHttpUrl(raw: string | null | undefined): string | null {
  if (!raw) return null
  const trimmed = raw.trim()
  if (!trimmed) return null
  try {
    const parsed = new URL(trimmed)
    if (!parsed.username && !parsed.password && (parsed.protocol === 'https:' || parsed.protocol === 'http:')) {
      return parsed.href
    }
    return null
  } catch {
    return null
  }
}
