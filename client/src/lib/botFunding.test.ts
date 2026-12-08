import { describe, expect, it } from 'vitest'
import {
  buildBotChartArtifacts,
  collectMarketBotSymbols,
  extractBotChartOverlay,
  filterByFunding,
  fundingOf,
  isRealMode,
  MODE_DETAIL_LABEL,
  MODE_SHORT_LABEL,
  sheetRowsToCsv,
  splitByFunding,
  summarizeFundingCapital,
} from './botFunding'
import type { Bot, BotMode, OverviewSheetRow } from '../api/autotrade'
import type { Candle, Market } from '../api/types'

function makeBot(overrides: Partial<Bot>): Bot {
  return {
    id: 'bot-1',
    kind: 'single',
    category: 'swing',
    timeframe: '1d',
    name: '테스트 봇',
    market: 'KR',
    symbol: '005930',
    params: {},
    capital: 2_000_000,
    mode: 'paper',
    enabled: true,
    created_at: '2026-01-01T00:00:00Z',
    updated_at: '2026-01-01T00:00:00Z',
    state: {
      position: { qty: 0, entry_price: 0, entry_date: null },
      pending: [],
      last_run_date: null,
      last_price: null,
      trades: [],
      equity: [],
    },
    ...overrides,
  }
}

describe('botFunding helpers (MT-28 / MT-44)', () => {
  const sample: { id: string; mode: BotMode; market: Market; capital: number; enabled: boolean }[] = [
    { id: 'b1', mode: 'live', market: 'KR', capital: 2_000_000, enabled: true },
    { id: 'b2', mode: 'semi', market: 'US', capital: 1_500, enabled: false },
    { id: 'b3', mode: 'paper', market: 'KR', capital: 5_000_000, enabled: true },
    { id: 'b4', mode: 'paper', market: 'US', capital: 3_000, enabled: true },
  ]

  it('classifies live and semi as real money and paper as virtual money', () => {
    expect(isRealMode('live')).toBe(true)
    expect(isRealMode('semi')).toBe(true)
    expect(isRealMode('paper')).toBe(false)

    expect(fundingOf('live')).toBe('real')
    expect(fundingOf('semi')).toBe('real')
    expect(fundingOf('paper')).toBe('virtual')
  })

  it('splits and filters bots cleanly by funding type', () => {
    const split = splitByFunding(sample)
    expect(split.real.map((b) => b.id)).toEqual(['b1', 'b2'])
    expect(split.virtual.map((b) => b.id)).toEqual(['b3', 'b4'])

    expect(filterByFunding(sample, 'all').map((b) => b.id)).toEqual(['b1', 'b2', 'b3', 'b4'])
    expect(filterByFunding(sample, 'real').map((b) => b.id)).toEqual(['b1', 'b2'])
    expect(filterByFunding(sample, 'virtual').map((b) => b.id)).toEqual(['b3', 'b4'])
  })

  it('summarizes KRW and USD capital separately without mixing currencies', () => {
    const split = splitByFunding(sample)
    const realSum = summarizeFundingCapital(split.real)
    expect(realSum.krw).toBe(2_000_000)
    expect(realSum.usd).toBe(1_500)
    expect(realSum.enabled).toBe(1)
    expect(realSum.text).toBe('2,000,000원 + $1,500')

    const virtualSum = summarizeFundingCapital(split.virtual)
    expect(virtualSum.krw).toBe(5_000_000)
    expect(virtualSum.usd).toBe(3_000)
    expect(virtualSum.enabled).toBe(2)
    expect(virtualSum.text).toBe('5,000,000원 + $3,000')

    const krOnly = summarizeFundingCapital([sample[0]])
    expect(krOnly.text).toBe('2,000,000원')
    expect(summarizeFundingCapital([]).text).toBe('')
  })

  it('provides unmistakable Korean labels for every mode', () => {
    expect(MODE_SHORT_LABEL.live).toContain('실거래')
    expect(MODE_SHORT_LABEL.semi).toContain('반자동')
    expect(MODE_SHORT_LABEL.paper).toContain('모의')
    expect(MODE_DETAIL_LABEL.live).toContain('실제 금액')
    expect(MODE_DETAIL_LABEL.semi).toContain('실제 금액')
    expect(MODE_DETAIL_LABEL.paper).toContain('가상 금액')
  })

  it('exports separate real/virtual sheet rows to UTF-8 BOM CSV cleanly', () => {
    const row: OverviewSheetRow = {
      bot_id: 'b1',
      name: '실전, 삼성봇',
      market: 'KR',
      kind: 'single',
      category: 'swing',
      mode: 'live',
      funding: 'real',
      enabled: true,
      capital: 2_000_000,
      capital_krw: 2_000_000,
      invested: 700_000,
      invested_krw: 700_000,
      cash: 1_500_000,
      cash_krw: 1_500_000,
      equity: 2_200_000,
      equity_krw: 2_200_000,
      pnl: 200_000,
      pnl_krw: 200_000,
      return_pct: 10,
      held_count: 1,
      held_qty: 10,
      held_summary: '삼성전자 10주',
      holdings: [],
      trades: 3,
      win_rate_pct: 66.7,
      last_run_date: '2026-12-08',
      has_run: true,
      pending_approval_orders: 0,
      tripped: false,
    }
    const csv = sheetRowsToCsv([row])
    expect(csv.startsWith('\uFEFF자금구분,봇 이름')).toBe(true)
    expect(csv).toContain('실제 투자,"실전, 삼성봇",swing,KR')
    expect(csv).toContain('삼성전자 10주')
  })

  it('collects market bot symbols separated into real and virtual groups and builds distinct chart overlays', () => {
    const liveBot = makeBot({
      id: 'real-1',
      name: '실전 삼성 스윙',
      market: 'KR',
      symbol: '005930',
      symbol_names: { '005930': '삼성전자' },
      mode: 'live',
      enabled: true,
      state: {
        position: { qty: 10, entry_price: 70_000, entry_date: '2026-12-02' },
        pending: [],
        last_run_date: '2026-12-05',
        last_price: 75_000,
        trades: [
          {
            entry_date: '2026-12-02',
            entry_price: 70_000,
            qty: 10,
            entry_reason: '돌파',
            exit_date: null,
            exit_price: null,
            exit_reason: '',
            pnl: null,
            return_pct: null,
          },
        ],
        equity: [],
      },
    })

    const paperMultiBot = makeBot({
      id: 'virt-1',
      kind: 'multi_daytrade',
      category: 'daytrade',
      name: '가상 멀티 단타',
      market: 'KR',
      symbol: 'MULTI',
      mode: 'paper',
      enabled: true,
      extract_mode: 'once',
      locked_symbols: ['005930', '000660'],
      symbol_names: { '005930': '삼성전자', '000660': 'SK하이닉스' },
      state: {
        position: { qty: 0, entry_price: 0, entry_date: null },
        positions: {
          '005930': { qty: 5, entry_price: 72_000, name: '삼성전자' },
        },
        last_prices: { '005930': 75_000 },
        pending: [],
        last_run_date: '2026-12-05',
        last_price: 75_000,
        trades: [
          {
            symbol: '005930',
            entry_date: '2026-12-03',
            entry_price: 72_000,
            qty: 5,
            entry_reason: '변동성돌파',
            exit_date: '2026-12-04',
            exit_price: 74_000,
            exit_reason: '익절',
            pnl: 10_000,
            return_pct: 2.78,
          },
        ],
        equity: [],
      },
    })

    const marketSymbols = collectMarketBotSymbols([liveBot, paperMultiBot], 'KR')
    expect(marketSymbols.real).toHaveLength(1)
    expect(marketSymbols.real[0]).toMatchObject({ symbol: '005930', name: '삼성전자', held: true, totalQty: 10, avgEntryPrice: 70_000 })
    expect(marketSymbols.virtual.map((x) => [x.symbol, x.held])).toEqual([
      ['005930', true],
      ['000660', false],
    ])

    const overlay = extractBotChartOverlay([liveBot, paperMultiBot], 'KR', '005930')
    expect(overlay.real).toHaveLength(1)
    expect(overlay.virtual).toHaveLength(1)

    const candles: Candle[] = [
      { time: Date.parse('2026-12-02T00:00:00Z') / 1000, open: 69500, high: 71000, low: 69000, close: 70500, volume: 1000 },
      { time: Date.parse('2026-12-03T00:00:00Z') / 1000, open: 71000, high: 73000, low: 70500, close: 72500, volume: 1200 },
      { time: Date.parse('2026-12-04T00:00:00Z') / 1000, open: 72500, high: 74500, low: 72000, close: 74000, volume: 1100 },
    ]
    const artifacts = buildBotChartArtifacts(overlay, candles, { showReal: true, showVirtual: true })
    expect(artifacts.priceLines).toHaveLength(2)
    expect(artifacts.priceLines[0]).toMatchObject({ price: 70_000, dashed: false })
    expect(artifacts.priceLines[1]).toMatchObject({ price: 72_000, dashed: true })
    expect(artifacts.markers.some((m) => m.text === '💰실제매수')).toBe(true)
    expect(artifacts.markers.some((m) => m.text === '🧪가상매수')).toBe(true)
    expect(artifacts.markers.some((m) => m.text === '🧪가상매도')).toBe(true)

    const realOnly = buildBotChartArtifacts(overlay, candles, { showReal: true, showVirtual: false })
    expect(realOnly.priceLines).toHaveLength(1)
    expect(realOnly.markers.every((m) => m.text?.startsWith('💰'))).toBe(true)
  })

  it('resolves missing bot stock names from watchlist and live quote extraNames dictionary', () => {
    const legacyBot = makeBot({
      id: 'legacy-1',
      name: '레거시 단타봇',
      market: 'KR',
      symbol: '042700',
      mode: 'live',
      enabled: true,
      state: {
        position: { qty: 3, entry_price: 90_000, entry_date: '2026-12-08' },
        pending: [],
        last_run_date: '2026-12-08',
        last_price: 92_000,
        trades: [],
        equity: [],
      },
    })
    const withoutExtra = collectMarketBotSymbols([legacyBot], 'KR')
    expect(withoutExtra.real[0].name).toBe('042700')

    const withExtra = collectMarketBotSymbols([legacyBot], 'KR', { '042700': '한미반도체' })
    expect(withExtra.real[0].name).toBe('한미반도체')
  })
})
