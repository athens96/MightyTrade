import { afterEach, describe, expect, it, vi } from 'vitest'
import { marketApi } from './market'

const mockResponse = (data: unknown) => vi.stubGlobal('fetch', vi.fn(async () => Response.json(data)))
const stock = { market: 'US', symbol: 'AAPL', price: 140, currency: 'USD', time: 200, change: 1, change_pct: 0.72 }
afterEach(() => vi.unstubAllGlobals())

describe('요청한 시장과 종목에 맞는 자료만 표시', () => {
  it('무료 제목을 링크 없이 보존하고 전체 시장 요청과 종목 요청을 분리한다', async () => {
    const news = [{ title: '공개 제목', publisher: '뉴스', link: '', published_at: null }]
    const feed = { market: 'US', symbol: 'AAPL', source: 'yahoo', stale: false, updated_at: '2026-12-11T20:00:00Z', news }
    const signal = new AbortController().signal
    mockResponse(feed)
    await expect(marketApi.news('US', 'AAPL', signal)).resolves.toEqual(feed)
    expect(fetch).toHaveBeenCalledWith('/api/market/news?market=US&symbol=AAPL', expect.objectContaining({ signal, cache: 'no-store' }))
    await expect(marketApi.news('US', 'NVDA')).rejects.toThrow()
    await expect(marketApi.news('US', null)).rejects.toThrow()
    mockResponse({ ...feed, symbol: null })
    await expect(marketApi.news('US', null)).resolves.toHaveProperty('news', news)
    expect(fetch).toHaveBeenCalledWith('/api/market/news?market=US', expect.anything())
    await expect(marketApi.news('KR', null)).rejects.toThrow()
    await expect(marketApi.news('US', 'AAPL')).rejects.toThrow()
    mockResponse({ ...feed, news: [{ ...news[0], title: null }] })
    await expect(marketApi.news('US', 'AAPL')).rejects.toThrow()
  })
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
  it('출처와 시각을 검사하고 잘못된 봉이나 순서가 뒤집힌 봉을 차트에 보내지 않는다', async () => {
    const bar = { time: 1000, open: 110, high: 115, low: 99, close: 104, volume: 330 }
    const frame = { market: 'US', symbol: 'AAPL', interval: '1d', provider: 'toss' }
    for (const candles of [[{ ...bar, high: 50 }], [{ ...bar, volume: -2 }], [bar, bar], [bar, { ...bar, time: 800 }]]) {
      mockResponse({ ...frame, candles })
      await expect(marketApi.candles('US', 'AAPL', '1d')).rejects.toThrow()
    }
    mockResponse({ ...frame, candles: [bar] })
    await expect(marketApi.candles('US', 'AAPL', '1d')).resolves.toHaveProperty('provider', 'toss')
    mockResponse({ quote: stock, provider: 'unknown' })
    await expect(marketApi.quote('US', 'AAPL')).rejects.toThrow()
    mockResponse({ quote: { ...stock, time: 0 }, provider: 'toss' })
    await expect(marketApi.quote('US', 'AAPL')).rejects.toThrow()
    mockResponse({ quote: { ...stock, reported_time: 'yesterday' }, provider: 'toss' })
    await expect(marketApi.quote('US', 'AAPL')).rejects.toThrow()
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
