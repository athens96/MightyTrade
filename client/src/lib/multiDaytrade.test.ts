import { describe, expect, it } from 'vitest'
import type { Bot } from '../api/autotrade'
import { formatMultiStockLabel, getMultiBotStocks } from './multiDaytrade'

function makeMultiBot(overrides: Partial<Bot> = {}): Bot {
  return {
    id: 'b1',
    kind: 'multi_daytrade',
    category: 'daytrade',
    timeframe: '1d',
    name: '멀티단타 테스트',
    market: 'KR',
    symbol: 'EXT:larry_low_noise:kr_all_150:TOP8',
    strategy: 'vol_breakout',
    extractor: 'larry_low_noise',
    extract_mode: 'daily',
    params: { k: 0.5, ma_filter: 5 },
    capital: 5_000_000,
    mode: 'paper',
    enabled: false,
    created_at: '2026-12-01T00:00:00Z',
    updated_at: '2026-12-01T00:00:00Z',
    state: {
      position: { qty: 0, entry_price: 0, entry_date: null },
      positions: {},
      pending: [],
      last_run_date: null,
      last_price: null,
      last_candidates: [],
      trades: [],
      equity: [],
    },
    ...overrides,
  }
}

describe('getMultiBotStocks', () => {
  it('returns manually picked custom_list stocks with names and held status', () => {
    const bot = makeMultiBot({
      extractor: 'custom_list',
      custom_symbols: ['005930', '000660'],
      symbol_names: { '005930': '삼성전자', '000660': 'SK하이닉스' },
      state: {
        position: { qty: 0, entry_price: 0, entry_date: null },
        positions: { '005930': { qty: 10, entry_price: 70000, name: '삼성전자' } },
        pending: [],
        last_run_date: null,
        last_price: null,
        trades: [],
        equity: [],
      },
    })
    const res = getMultiBotStocks(bot)
    expect(res.kind).toBe('picked')
    expect(res.items).toEqual([
      { symbol: '005930', name: '삼성전자', held: true },
      { symbol: '000660', name: 'SK하이닉스', held: false },
    ])
    expect(formatMultiStockLabel(res.items[0])).toBe('삼성전자 (005930)')
    expect(formatMultiStockLabel(res.items[0], true)).toBe('삼성전자')
  })

  it('returns locked symbols for once mode and daily locked symbols for daily mode', () => {
    const onceBot = makeMultiBot({
      extract_mode: 'once',
      locked_symbols: ['012450', '042700'],
      symbol_names: { '012450': '한화에어로스페이스' },
    })
    const onceRes = getMultiBotStocks(onceBot)
    expect(onceRes.kind).toBe('locked')
    expect(onceRes.items.map((i) => formatMultiStockLabel(i))).toEqual([
      '한화에어로스페이스 (012450)',
      '042700',
    ])

    const dailyBot = makeMultiBot({
      extract_mode: 'daily',
      daily_locked_date: '2026-12-01',
      daily_locked_symbols: ['005380', '035420'],
      symbol_names: { '005380': '현대차', '035420': 'NAVER' },
    })
    const dailyRes = getMultiBotStocks(dailyBot)
    expect(dailyRes.kind).toBe('daily')
    expect(dailyRes.hint).toContain('2026-12-01')
    expect(dailyRes.items.map((i) => i.name)).toEqual(['현대차', 'NAVER'])
  })

  it('falls back to last_candidates for intraday mode', () => {
    const intraBot = makeMultiBot({
      strategy: 'vwap_pullback',
      extractor: 'volume_surge',
      extract_mode: 'intraday',
      state: {
        position: { qty: 0, entry_price: 0, entry_date: null },
        positions: {},
        pending: [],
        last_run_date: null,
        last_price: null,
        last_candidates: [
          { symbol: 'NVDA', name: 'NVIDIA', price: 140, change_pct: 3.2, qualified: true, reject_reason: null, score: 92 },
          { symbol: 'TSLA', name: 'Tesla', price: 350, change_pct: 2.1, qualified: true, reject_reason: null, score: 85 },
        ],
        trades: [],
        equity: [],
      },
    })
    const res = getMultiBotStocks(intraBot)
    expect(res.kind).toBe('intraday')
    expect(res.items.map((i) => formatMultiStockLabel(i))).toEqual(['NVIDIA (NVDA)', 'Tesla (TSLA)'])
  })
})
