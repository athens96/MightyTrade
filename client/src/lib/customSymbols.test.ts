import { describe, expect, it } from 'vitest'
import {
  addCustomSymbols,
  isValidMarketSymbol,
  parseCustomSymbols,
  toggleCustomSymbol,
} from './customSymbols'

describe('customSymbols helpers', () => {
  it('parses, uppercases, deduplicates, and caps symbol lists', () => {
    expect(parseCustomSymbols('nvda, TSLA; aapl\nnvda  pltr')).toEqual(['NVDA', 'TSLA', 'AAPL', 'PLTR'])
    expect(parseCustomSymbols('A,B,C,D', 3)).toEqual(['A', 'B', 'C'])
  })

  it('toggles individual symbols on and off within maxCount', () => {
    const added = toggleCustomSymbol('NVDA, TSLA', 'pltr', 20)
    expect(added).toBe('NVDA, TSLA, PLTR')
    const removed = toggleCustomSymbol(added, 'TSLA', 20)
    expect(removed).toBe('NVDA, PLTR')
    // Respects maxCount cap
    expect(toggleCustomSymbol('NVDA, TSLA', 'AAPL', 2)).toBe('NVDA, TSLA')
  })

  it('validates market symbols and reports invalid or capped additions', () => {
    expect(isValidMarketSymbol('KR', '005930')).toBe(true)
    expect(isValidMarketSymbol('KR', 'AAPL')).toBe(false)
    expect(isValidMarketSymbol('US', 'BRK.B')).toBe(true)
    expect(isValidMarketSymbol('US', '005930')).toBe(false)

    const res = addCustomSymbols('NVDA', ['TSLA', '005930', 'AAPL', 'AMD'], 'US', 3)
    expect(res.next).toBe('NVDA, TSLA, AAPL')
    expect(res.added).toEqual(['TSLA', 'AAPL'])
    expect(res.invalid).toEqual(['005930'])
    expect(res.capped).toBe(true)
  })
})
