import { describe, expect, it } from 'vitest'
import { formatUnits, parseUnits, positionSize, type PlanInput } from './positionSize'
import type { Market } from '../api/types'

const input: PlanInput = {
  cash: '5,000,000', budget: '100000', entry: '50000', stop: '48000', target: '55000',
  commission: '0', tax: '0', slippage: '0', gap: '5',
}
function calc(opts: Partial<PlanInput> = {}, market: Market = 'KR') {
  const result = positionSize(market, { ...input, ...opts })
  if (!result.ok) throw new Error(result.error)
  return result.value
}

describe('정수 단위의 매수 계획', () => {
  it('손실 예산과 현금 중 먼저 닿는 금액까지 한 주씩 계산한다', () => {
    expect(calc()).toMatchObject({ quantity: 50n, byLoss: 50n, byCash: 100n, cost: 2500000n, atStop: -100000n,
      atTarget: 250000n, atGap: -220000n, breakEven: 50000n, rewardRatio: 2.5 })
    expect(calc({ cash: '149999' })).toMatchObject({ quantity: 2n, atTarget: 10000n, cost: 100000n })
    expect(calc({ budget: '1999' })).toMatchObject({ quantity: 0n, cost: 0n, atTarget: 0n })
    expect(calc({ gap: '100' }).atGap).toBe(-2500000n)
  })

  it('수수료를 매수·매도 양쪽에 적용하고 매도 세금과 불리한 가격 변동을 반영한다', () => {
    const plan = calc({ commission: '0.1', tax: '0.2', slippage: '1' })
    // 매수 50,550.5원, 손절 회수 47,377.44원, 목표 회수 54,286.65원
    expect(plan).toMatchObject({ quantity: 31n, cost: 1567066n, atStop: -98365n, atTarget: 115820n })
    expect(plan.breakEven).toBe(51215n)
    expect(plan.atGap).toBeLessThan(plan.atStop)
    expect(calc({ commission: '1', target: '50500' }).atTarget).toBeLessThan(0n)
  })

  it('달러는 센트 예산과 소수점 4자리 주가를 구분하고 부동소수점 경계에서 한 주를 누락하지 않는다', () => {
    const small = calc({ cash: '0.30', budget: '0.03', entry: '0.10', stop: '0.09', target: '0.1255' }, 'US')
    expect(small).toMatchObject({ quantity: 3n, cost: 30n, atStop: -3n, atTarget: 7n, breakEven: 1000n })
    expect(formatUnits(-123456n, 2)).toBe('-1,234.56')
    expect(formatUnits(999n, 4)).toBe('0.0999')
    expect(formatUnits(0n, 0)).toBe('0')
    const cheap = calc({ cash: '1', budget: '0.01', entry: '0.0003', stop: '0.0002', target: '0.0004' }, 'US')
    expect(cheap.quantity).toBe(100n)
  })

  it('지수 표기·잘못된 구분자·소수점 초과·누락·손절과 목표 역전은 계산하지 않는다', () => {
    for (const raw of ['', '1e3', '1,00', '1..2', '3.456', '-1', '0x12', '1천', '10%', '9'.repeat(90)]) {
      expect(parseUnits(raw, 2)).toBeNull()
    }
    expect(parseUnits(' 1,235.4 ', 2)).toBe(123540n)
    expect(parseUnits('0.1', 0)).toBeNull()
    for (const overrides of [{ stop: '50000' }, { stop: '0' }, { target: '45000' }, { commission: '10', tax: '90' },
      { budget: '0' }, { cash: '' }, { gap: '100.01' }, { slippage: '100' }, { entry: '50000.5' }]) {
      expect(positionSize('KR', { ...input, ...overrides }).ok).toBe(false)
    }
  })

  it('최대 수량은 항상 예산 이내이고 비용이 오를 때 증가하지 않는다', () => {
    for (let i = 1; i <= 150; i++) {
      const args = { cash: String(5_000_000 - 8927 * i), budget: String(2345 * i), tax: String(i / 100), slippage: String(i / 100) }
      const plan = calc(args)
      expect(plan.cost).toBeLessThanOrEqual(BigInt(args.cash))
      expect(-plan.atStop).toBeLessThanOrEqual(BigInt(args.budget))
      expect(plan.atGap).toBeLessThanOrEqual(plan.atStop)
      expect(calc({ ...args, commission: '0.2' }).quantity).toBeLessThanOrEqual(plan.quantity)
    }
  })
})
