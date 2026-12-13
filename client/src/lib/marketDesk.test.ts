import { describe, expect, it } from 'vitest'
import type { WatchItem } from '../api/types'
import { breadth, changeOf, deskPath, deskRows, deskSection, findStocks, mergeUniverse, signed, sortRows, validSymbol } from './marketDesk'

const apple: WatchItem = { market: 'US', name: '애플', symbol: 'AAPL' }
const ms: WatchItem = { market: 'US', name: '마이크로소프트', symbol: 'MSFT' }
const google: WatchItem = { market: 'US', name: '알파벳', symbol: 'GOOG' }
const kr: WatchItem = { market: 'KR', name: '삼성전자', symbol: '005930' }
const all = mergeUniverse('US', [apple, ms, kr], { real: [apple, google], virtual: [google, ms] })

describe('내 종목 등락 지도', () => {
  it('관심과 봇이 겹쳐도 시장을 섞거나 두 번 세지 않는다', () => {
    expect(all.map(s => [s.symbol, s.watch, s.real, s.virtual])).toEqual([
      ['AAPL', true, true, false], ['MSFT', true, false, true], ['GOOG', false, true, true],
    ])
  })
  it('조회 실패, 지연, 기준가 누락, 잘못된 가격은 모두 미확인이다', () => {
    const rows = deskRows(all, {
      AAPL: { symbol: 'AAPL', price: 200, prev_close: 190, receivedAt: 1 },
      MSFT: { symbol: 'MSFT', price: 300, change_pct: 0, receivedAt: 10000 },
      GOOG: { symbol: 'GOOG', error: 'fail', price: 82, prev_close: 75, receivedAt: 10000 },
    }, 11000, 3000)
    expect(breadth(rows)).toEqual({ up: 0, down: 0, flat: 0, unknown: 3, count: 0, mean: null })
    expect(rows[0].stale).toBe(true)
    expect(changeOf({ symbol: 'A', price: NaN, prev_close: 100 })).toBeNull()
    expect(changeOf({ symbol: 'A', price: 100, prev_close: 0 })).toBeNull()
    expect(signed(-0.001)).toBe('0.00%')
  })
  it('장중에 원본 시세가 5분 넘게 늦거나 조회가 끊기면 지도 평균에서 뺀다', () => {
    const quotes = { AAPL: { symbol: 'AAPL', price: 101, prev_close: 100, receivedAt: 401000, reported_time: 100 } }
    expect(deskRows(all, quotes, 401000, 20000, true)[0].stale).toBe(true)
    expect(deskRows(all, quotes, 401000, 20000, false)[0].stale).toBe(false)
    expect(deskRows(all, quotes, 401000, 20000, false, true)[0].stale).toBe(true)
  })
  it('확인된 종목만 같은 비중으로 평균하고, 정렬해도 원본 순서를 지킨다', () => {
    const rows = deskRows(all, {
      AAPL: { symbol: 'AAPL', price: 100, prev_close: 100, receivedAt: 9000 },
      MSFT: { symbol: 'MSFT', price: 101, prev_close: 100, receivedAt: 9000 },
      GOOG: { symbol: 'GOOG', price: 96, prev_close: 100, receivedAt: 9000 },
    }, 10000, 1000)
    expect(breadth(rows)).toEqual({ up: 1, flat: 1, down: 1, count: 3, mean: -1, unknown: 0 })
    expect(sortRows(rows, 'swing').map(r => r.stock.symbol)).toEqual(['GOOG', 'MSFT', 'AAPL'])
    expect(sortRows(rows, 'gainers')[0].stock.symbol).toBe('MSFT')
    expect(sortRows(rows, 'losers')[0].stock.symbol).toBe('GOOG')
    expect(rows[0].stock.symbol).toBe('AAPL')
  })
})

describe('통합 검색과 이동', () => {
  it('시장별 종목을 구분하고 정확히 일치하는 코드를 우선한다', () => {
    const remote = [ms, apple, kr].map(item => ({ ...item, english_name: '', exchange: '' }))
    const rows = findStocks({ market: 'US', query: 'aapl', local: [kr, apple], remote })
    expect(rows).toEqual([apple, ms])
    expect(validSymbol('US', 'BRK.B')).toBe(true)
    expect(validSymbol('US', 'A/B')).toBe(false)
    expect(validSymbol('KR', '005930')).toBe(true)
    expect(validSymbol('KR', '00593')).toBe(false)
  })
  it('공유할 수 있는 화면 주소를 정해 두고 유효하지 않은 값은 요약으로 연다', () => {
    expect(deskPath(deskSection('compare'))).toBe('/desk?view=compare')
    expect(deskPath(deskSection('tools'))).toBe('/desk?view=tools')
    expect(deskPath(deskSection('//other'))).toBe('/desk')
  })
})
