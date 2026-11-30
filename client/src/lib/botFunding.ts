import type { Bot, BotFunding, BotMode } from '../api/autotrade'

export type FundingFilter = 'all' | 'real' | 'virtual'

export const isRealMode = (mode: BotMode): boolean => mode === 'live' || mode === 'semi'

export const fundingOf = (mode: BotMode): BotFunding => (isRealMode(mode) ? 'real' : 'virtual')

export const MODE_SHORT_LABEL: Record<BotMode, string> = {
  paper: '🧪 모의',
  semi: '💰 반자동',
  live: '💰 실거래',
}

export const MODE_PLAIN_LABEL: Record<BotMode, string> = {
  paper: '모의 (가상)',
  semi: '승인 후 주문 (실제)',
  live: '실거래 (실제)',
}

export const MODE_DETAIL_LABEL: Record<BotMode, string> = {
  paper: '가상 금액 · 모의투자',
  semi: '실제 금액 · 승인 후 주문(반자동)',
  live: '실제 금액 · 실거래(완전자동)',
}

export function splitByFunding<T extends { mode: BotMode }>(items: readonly T[]): { real: T[]; virtual: T[] } {
  const real: T[] = []
  const virtual: T[] = []
  for (const item of items) {
    if (isRealMode(item.mode)) real.push(item)
    else virtual.push(item)
  }
  return { real, virtual }
}

export function filterByFunding<T extends { mode: BotMode }>(items: readonly T[], filter: FundingFilter): T[] {
  if (filter === 'all') return [...items]
  return items.filter((item) => fundingOf(item.mode) === filter)
}

export function summarizeFundingCapital(bots: readonly Pick<Bot, 'market' | 'capital' | 'enabled'>[]): {
  krw: number
  usd: number
  enabled: number
  text: string
} {
  let krw = 0
  let usd = 0
  let enabled = 0
  for (const b of bots) {
    if (b.market === 'KR') krw += b.capital
    else usd += b.capital
    if (b.enabled) enabled += 1
  }
  const parts: string[] = []
  if (krw > 0) parts.push(`${Math.round(krw).toLocaleString()}원`)
  if (usd > 0) parts.push(`$${usd.toLocaleString(undefined, { maximumFractionDigits: 2 })}`)
  return {
    krw,
    usd,
    enabled,
    text: parts.join(' + '),
  }
}
