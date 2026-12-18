import { describe, expect, it } from 'vitest'
import { accountSummary, positionsSnapshot } from './accountSummary'
import { livePositions, positionTotals, selectPositions } from './livePositions'
import type { Bot } from '../api/autotrade'

const kr = { symbol: '005930', name: '삼성전자', quantity: 3, currency: 'KRW', averagePurchasePrice: 100, lastPrice: 120 }
const us = { symbol: 'AAPL', name: '애플', quantity: 0.5, currency: 'USD', averagePurchasePrice: 200, lastPrice: 190 }
const snapshot = { broker: 'toss', as_of: '2026-12-18T01:20:00Z', warnings: [], holdings: { items: [kr, us] } }
const held = (items: unknown[]) => accountSummary({ holdings: { items } }).holdings.items
const bot = (name: string, options: Partial<Bot> = {}): Bot => ({
  id: name, name, kind: 'single', category: 'swing', timeframe: '1d', symbol: kr.symbol, market: 'KR',
  enabled: true, mode: 'live', params: {}, capital: 1000, created_at: '', updated_at: '',
  state: { position: { qty: 1, entry_price: 110, entry_date: null }, pending: [], trades: [],
    equity: [], last_price: 10, last_run_date: null },
  ...options,
})

describe('실거래 보유 현황', () => {
  it('실전 여부가 확인된 계좌만 열고 모의 잔고와 잘못된 응답을 막는다', () => {
    expect(positionsSnapshot(snapshot).items).toHaveLength(2)
    expect(positionsSnapshot({ ...snapshot, broker: 'kiwoom', kiwoom_mock: true })).toMatchObject({ mock: true, items: [] })
    expect(positionsSnapshot({ ...snapshot, broker: 'kiwoom', kiwoom_mock: false }).items).toHaveLength(2)
    for (const data of [{ broker: 'kiwoom' }, { broker: 'unknown' }, { as_of: '' }, { holdings: null }]) {
      expect(() => positionsSnapshot({ ...snapshot, ...data })).toThrow()
    }
  })
  it('계좌 수량을 한 번만 세고 모의·감시·미체결과 이미 팔린 종목을 빼며 일시 정지 중인 봇의 보유는 남긴다', () => {
    const multi = bot('승인 봇', { mode: 'semi', kind: 'multi_daytrade', enabled: false, symbol: 'EXT:sample' })
    multi.state.positions = { '005930': { qty: 2, entry_price: 90 }, '000660': { qty: 1, entry_price: 123 } }
    const watch = bot('대기')
    watch.state.position.qty = 0
    watch.state.pending.push({ side: 'BUY' })
    const rows = livePositions(held([kr, us, { ...kr, symbol: '000660', quantity: 0 }]),
      [bot('실전'), multi, watch, bot('모의', { mode: 'paper' }), bot('다른 시장', { market: 'US' })])
    expect(rows).toHaveLength(2)
    expect(rows[0]).toMatchObject({ symbol: '005930', quantity: 3, price: 120, cost: 300, value: 360, pnl: 60, rate: 20 })
    expect(rows[0].bots.map(b => b.name)).toEqual(['실전', '승인 봇'])
    expect(rows[1]).toMatchObject({ market: 'US', quantity: 0.5, cost: 100, value: 95, pnl: -5, rate: -5, bots: [] })
    expect(livePositions([], [multi])).toEqual([])
  })
  it('같은 통화의 동일 종목은 수량으로 평단을 가중하고 각 시장의 매입금액으로 수익률을 계산한다', () => {
    const rows = livePositions(held([kr, { ...kr, quantity: 1, averagePurchasePrice: 140 }, us,
      { ...kr, symbol: '000660', quantity: 2, averagePurchasePrice: 180, lastPrice: 160 }]), [])
    expect(rows[0]).toMatchObject({ quantity: 4, avg: 110, value: 480, cost: 440, pnl: 40 })
    expect(positionTotals(rows, 'KR')).toMatchObject({ count: 2, value: 800, pnl: 0, rate: 0, priced: 2 })
    expect(positionTotals(rows, 'US')).toMatchObject({ count: 1, value: 95, pnl: -5, rate: -5 })
  })
  it('미제공·0원·서로 다른 시세를 보합으로 꾸미지 않고 계산한 종목 수를 구분한다', () => {
    const rows = livePositions(held([kr, { ...kr, lastPrice: 122 }, { ...us, lastPrice: 0 },
      { ...kr, symbol: '000660', averagePurchasePrice: null }, { ...kr, symbol: '030200', lastPrice: 100 },
      { ...us, symbol: 'NOCUR', currency: null }]), [])
    expect(rows[0]).toMatchObject({ price: null, rate: null, pnl: null })
    expect(rows[1]).toMatchObject({ price: null, rate: null, value: null })
    expect(rows[2]).toMatchObject({ price: 120, avg: null, rate: null })
    expect(rows[3]).toMatchObject({ rate: 0, pnl: 0 })
    expect(rows[4].market).toBeNull()
    expect(positionTotals(rows, 'KR')).toMatchObject({ count: 3, priced: 1, value: 300, pnl: 0, rate: 0 })
    expect(positionTotals(rows, 'US')).toMatchObject({ count: 1, priced: 0, value: null, pnl: null, rate: null })
  })
  it('종목·봇 이름 검색과 시장, 수익·손실 필터를 함께 적용하고 미확인 수익률은 항상 마지막에 둔다', () => {
    const rows = livePositions(held([{ ...us, symbol: 'NVDA', lastPrice: null }, us, kr]), [bot('아침 돌파')])
    const symbols = (options: Parameters<typeof selectPositions>[1]) => selectPositions(rows, options).map(r => r.symbol)
    expect(symbols({ sort: 'highest' })).toEqual(['005930', 'AAPL', 'NVDA'])
    expect(symbols({ sort: 'lowest' })).toEqual(['AAPL', '005930', 'NVDA'])
    expect(symbols({ market: 'KR', query: '아침돌파', botsOnly: true })).toEqual(['005930'])
    expect(symbols({ market: 'US', query: 'aap', outcome: 'loss' })).toEqual(['AAPL'])
    expect(symbols({ outcome: 'gain' })).toEqual(['005930'])
    expect(symbols({ outcome: 'unknown' })).toEqual(['NVDA'])
    expect(symbols({ market: 'US', botsOnly: true })).toEqual([])
  })
})
