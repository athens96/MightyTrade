import { describe, expect, it } from 'vitest'
import { combineHeadlines, loadHeadlines, upcoming, type BriefingRecord, type HeadlineBatch } from './briefing'
import { loadInPairs } from './deskRequests'

function story(symbol: string, link: string, published_at: string | null, date = '2026-02-05'): BriefingRecord {
  return {
    stock: { symbol, name: symbol, market: 'US' }, marketDate: '2026-02-03',
    news: [{ title: symbol + ' 뉴스', link, publisher: '경제지', published_at }],
    newsSource: 'yahoo', calendarSource: 'yahoo', earningsSource: 'manual',
    earningsDate: date, dividendDate: '2026-02-03', stale: false,
  }
}

describe('관심종목 브리핑', () => {
  it('기사 식별자는 지키고 추적용 주소만 제거해 관련 종목을 한 기사에 모은다', () => {
    const a = story('A', 'https://news.test/read?id=13&utm_source=test#bottom', '2026-02-03T01:02:03Z')
    const b = story('B', 'https://news.test/read?id=13', '2026-02-03T11:03:11+09:00')
    const c = story('C', 'https://news.test/read?id=14', '2026-02-03T08:30:00+09:00')
    const d = story('D', 'javascript:example', null)
    const merged = combineHeadlines([a, d, c, b])
    expect(merged).toHaveLength(3)
    expect(merged[0].stocks.map(s => s.symbol).sort()).toEqual(['A', 'B'])
    expect(merged[0].title).toBe('B 뉴스')
    expect(merged[1].title).toBe('C 뉴스')
    expect(merged[2].href).toBeNull()
  })
  it('느린 종목을 기다리지 않고 기사를 표시하며 실패·0건·이전 자료를 구분한다', async () => {
    const stocks = ['AAPL', 'NVDA', 'MSFT', 'QQQ'].map(symbol => story(symbol, '', null).stock)
    const updates: HeadlineBatch[] = []
    let resume!: () => void
    const pending = new Promise<void>(resolve => { resume = resolve })
    const result = await loadHeadlines(stocks, new AbortController().signal, batch => {
      updates.push(batch)
      if (batch.completed === 1) resume()
    }, async ({ market, symbol }) => {
      if (symbol === 'AAPL') await pending
      if (symbol === 'MSFT') throw new Error('no connection')
      return {
        symbol, market, updated_at: '2026-12-11T19:00:00Z', source: 'yahoo', stale: symbol === 'NVDA',
        news: symbol === 'QQQ' ? [] : story(symbol, '', null).news,
      }
    })
    expect(updates[0].news.map(n => n.title)).toEqual(['NVDA 뉴스'])
    expect(result.news).toHaveLength(2)
    expect(result.completed).toBe(4)
    expect(result.failed).toEqual(['MSFT'])
    expect(result.empty).toEqual(['QQQ'])
    expect(result.stale).toEqual(['NVDA'])
  })
  it('종목 선택이 바뀌면 뒤늦은 기사로 기존 화면을 덮지 않는다', async () => {
    const controller = new AbortController()
    const updates: HeadlineBatch[] = []
    await expect(loadHeadlines([story('A', '', null).stock], controller.signal, b => updates.push(b), async stock => {
      controller.abort()
      return { ...stock, updated_at: '2026-12-11T19:00:00Z', source: 'yahoo', news: [], stale: false }
    })).rejects.toThrow()
    expect(updates).toEqual([])
  })
  it('각 시장의 오늘 이후만 표시하고 오래된 일정은 구분한다', () => {
    const a = story('A', '', null, '2026-02-02')
    const b = { ...story('B', '', null), stale: true }
    const events = upcoming([a, b])
    expect(events.map(e => [e.stock.symbol, e.type, e.stale])).toEqual([
      ['A', '배당락', false], ['B', '배당락', false], ['B', '실적', true],
    ])
  })
  it('동시 요청을 두 개로 제한하고 선택 순서로 결과를 반환한다', async () => {
    let peak = 0
    let pending = 0
    const values = await loadInPairs([4, 3, 2, 1, 0], new AbortController().signal, async n => {
      peak = Math.max(peak, ++pending)
      await new Promise(resolve => setTimeout(resolve, n))
      pending--
      return n * n
    })
    expect(peak).toBe(2)
    expect(values).toEqual([16, 9, 4, 1, 0])
  })
  it('화면을 떠나면 대기 중인 종목에 새 요청을 보내지 않는다', async () => {
    const controller = new AbortController()
    const calls: number[] = []
    await expect(loadInPairs([1, 2, 3, 4], controller.signal, async n => {
      calls.push(n)
      if (n === 2) controller.abort()
    })).rejects.toThrow()
    expect(calls).toEqual([1, 2])
  })
})
