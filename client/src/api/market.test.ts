import { afterEach, describe, expect, it, vi } from 'vitest'
import { marketApi } from './market'

const mockResponse = (data: unknown) => vi.stubGlobal('fetch', vi.fn(async () => Response.json(data)))
const stock = { market: 'US', symbol: 'AAPL', price: 140, currency: 'USD', time: 200, change: 1, change_pct: 0.72 }
afterEach(() => vi.unstubAllGlobals())

describe('요청한 시장과 종목에 맞는 자료만 표시', () => {
  it('다른 종목의 재무·뉴스와 다른 주기의 차트를 거부한다', async () => {
    mockResponse({ market: 'US', symbol: 'AAPL', earnings: {}, news: [] })
    await expect(marketApi.research('US', 'SPY')).rejects.toThrow()
    mockResponse({ market: 'US', symbol: 'AAPL', interval: '1m', candles: [], provider: 'mock' })
    await expect(marketApi.candles('US', 'AAPL', '1d')).rejects.toThrow()
  })
  it('잘못된 통화나 0 이하의 시세로 현재가를 덮지 않는다', async () => {
    mockResponse({ quote: { ...stock, currency: 'KRW' }, provider: 'mock' })
    await expect(marketApi.quote('US', 'AAPL')).rejects.toThrow()
    mockResponse({ quote: { ...stock, price: 0 }, provider: 'mock' })
    await expect(marketApi.quote('US', 'AAPL')).rejects.toThrow()
    mockResponse({ quote: stock, provider: 'mock' })
    await expect(marketApi.quote('US', 'AAPL')).resolves.toMatchObject({ quote: { ...stock, provider: 'mock' } })
  })
  it('일괄 조회에서 누락, 다른 시장, 중복, 요청 밖 응답을 신뢰하지 않는다', async () => {
    mockResponse({ provider: 'mock', items: [
      stock, { ...stock, symbol: 'B' }, { ...stock, symbol: 'C', market: 'KR' },
      { ...stock, symbol: 'B', price: 33 }, { ...stock, symbol: 'OTHER' },
      { symbol: 'F', error: 'limit' },
    ] })
    const { items } = await marketApi.quotes('US', ['AAPL', 'B', 'C', 'D', 'F'])
    expect(items).toHaveLength(5)
    expect(items[0].price).toBe(140)
    expect(items.slice(1).every(r => r.error && !r.price)).toBe(true)
    expect(items.at(-1)?.error).toBe('limit')
  })
})
