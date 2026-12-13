import type { Market } from '../api/types'

export interface PlanInput {
  cash: string
  budget: string
  entry: string
  stop: string
  target: string
  commission: string
  tax: string
  slippage: string
  gap: string
}

export const blankPlan: PlanInput = { cash: '', budget: '', entry: '', stop: '', target: '',
  commission: '0', tax: '0', slippage: '0', gap: '3' }

export function parseUnits(raw: string, digits: number): bigint | null {
  const s = raw.trim().replace(/^\./, '0.')
  if (s.length > 30 || !Number.isInteger(digits) || digits < 0 || digits > 8
    || !/^(?:\d+|\d{1,3}(?:,\d{3})+)(?:\.\d+)?$/.test(s)) return null
  const [whole, fraction = ''] = s.replaceAll(',', '').split('.')
  if (whole.length > 15 || fraction.length > digits) return null
  return BigInt(whole + fraction.padEnd(digits, '0'))
}

export function formatUnits(amount: bigint, digits: number) {
  const sign = amount < 0n ? '-' : ''
  const text = (amount < 0n ? -amount : amount).toString().padStart(digits + 1, '0')
  const split = text.length - digits
  return sign + text.slice(0, split).replace(/\B(?=(\d{3})+(?!\d))/g, ',') + (digits ? '.' + text.slice(split) : '')
}

const ONE = 1_000_000n // one = 100.0000%
const ceil = (n: bigint, d: bigint) => (n + d - 1n) / d
const floor = (n: bigint, d: bigint) => n < 0n ? -ceil(-n, d) : n / d
const invalid = (field: keyof PlanInput, error: string) => ({ ok: false as const, field, error })

/**
 * Unleveraged long position. Price ticks are 1 KRW or 0.0001 USD, cash units 1 KRW or 0.01 USD.
 * Keep a common denominator through sizing, and round only the displayed totals conservatively.
 */
export function positionSize(market: Market, input: PlanInput) {
  const moneyDigits = market === 'KR' ? 0 : 2
  const priceDigits = market === 'KR' ? 0 : 4
  const cash = parseUnits(input.cash, moneyDigits)
  const budget = parseUnits(input.budget, moneyDigits)
  const entry = parseUnits(input.entry, priceDigits)
  const stop = parseUnits(input.stop, priceDigits)
  const target = parseUnits(input.target, priceDigits)
  const commission = parseUnits(input.commission, 4)
  const tax = parseUnits(input.tax, 4)
  const slide = parseUnits(input.slippage, 4)
  const gap = parseUnits(input.gap, 4)
  const moneyHint = market === 'KR' ? '1원 단위로' : '소수점 둘째 자리까지'
  const priceHint = market === 'KR' ? '1원 단위로' : '소수점 넷째 자리까지'
  if (!cash) return invalid('cash', `투자할 현금을 ${moneyHint} 입력하세요.`)
  if (!budget) return invalid('budget', `감수할 손실을 ${moneyHint} 입력하세요.`)
  if (!entry) return invalid('entry', `매수 예상가를 ${priceHint} 입력하세요.`)
  if (!stop || stop >= entry) return invalid('stop', `매수가보다 낮은 손절가를 ${priceHint} 입력하세요.`)
  if (!target || target <= entry) return invalid('target', `매수가보다 높은 목표가를 ${priceHint} 입력하세요.`)
  if (commission === null || commission >= ONE) return invalid('commission', '수수료는 0% 이상 100% 미만으로 입력하세요.')
  if (tax === null || commission + tax >= ONE) return invalid('tax', '매도 세금과 수수료의 합계는 100% 미만이어야 합니다.')
  if (slide === null || slide >= ONE) return invalid('slippage', '불리한 가격 차이는 0% 이상 100% 미만으로 입력하세요.')
  if (gap === null || gap > ONE) return invalid('gap', '추가 하락 폭은 0~100%로 입력하세요.')

  const scale = ONE ** 3n * 10n ** BigInt(priceDigits - moneyDigits)
  const paid = entry * (ONE + slide) * (ONE + commission) * ONE
  const payout = (ONE - slide) * (ONE - commission - tax)
  const proceeds = (px: bigint, drop = 0n) => px * (ONE - drop) * payout
  const loss = paid - proceeds(stop)
  const profit = proceeds(target) - paid
  const byLoss = budget * scale / loss
  const byCash = cash * scale / paid
  const quantity = byLoss < byCash ? byLoss : byCash
  const cost = ceil(quantity * paid, scale)
  const atTarget = floor(quantity * profit, scale)
  const atStop = -ceil(quantity * loss, scale)
  const atGap = floor(quantity * (proceeds(stop, gap) - paid), scale)
  const rewardRatio = Number(profit) / Number(loss)

  return { ok: true as const, value: {
    quantity, byLoss, byCash, cost, atTarget, atStop, atGap, rewardRatio,
    moneyDigits, priceDigits, cash, budget, entry, stop, target,
    lossPerShare: ceil(loss, scale),
    breakEven: ceil(paid, ONE * payout),
    gapPrice: stop * (ONE - gap) / ONE,
    cashLeft: cash - cost, lossLeft: budget + atStop,
    excessLoss: -atGap > budget ? -atGap - budget : 0n,
    targetCosts: ceil(quantity * ((target - entry) * (ONE ** 3n) - profit), scale),
  } }
}

export type PositionPlan = Extract<ReturnType<typeof positionSize>, { ok: true }>['value']
