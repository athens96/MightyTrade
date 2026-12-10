import type { Market } from '../api/types'

const KR_SYMBOL_RE = /^\d{6}$/
const US_SYMBOL_RE = /^[A-Z][A-Z0-9.-]{0,9}$/

export function isValidMarketSymbol(market: Market, raw: string): boolean {
  const sym = raw.trim().toUpperCase()
  return market === 'KR' ? KR_SYMBOL_RE.test(sym) : US_SYMBOL_RE.test(sym)
}

export function parseCustomSymbols(raw: string, maxCount = 20): string[] {
  const seen = new Set<string>()
  const out: string[] = []
  for (const part of raw.split(/[\s,;]+/)) {
    const sym = part.trim().toUpperCase()
    if (!sym || seen.has(sym)) continue
    seen.add(sym)
    out.push(sym)
    if (out.length >= maxCount) break
  }
  return out
}

export function formatCustomSymbols(symbols: string[]): string {
  return symbols.join(', ')
}

export function toggleCustomSymbol(raw: string, symbol: string, maxCount = 20): string {
  const sym = symbol.trim().toUpperCase()
  if (!sym) return raw
  const list = parseCustomSymbols(raw, maxCount)
  if (list.includes(sym)) {
    return formatCustomSymbols(list.filter((s) => s !== sym))
  }
  if (list.length >= maxCount) return formatCustomSymbols(list)
  return formatCustomSymbols([...list, sym])
}

export function addCustomSymbols(
  raw: string,
  additions: string[],
  market: Market,
  maxCount = 20,
): { next: string; added: string[]; invalid: string[]; capped: boolean } {
  const list = parseCustomSymbols(raw, maxCount)
  const seen = new Set(list)
  const added: string[] = []
  const invalid: string[] = []
  let capped = false

  for (const candidate of additions) {
    const sym = candidate.trim().toUpperCase()
    if (!sym) continue
    if (!isValidMarketSymbol(market, sym)) {
      invalid.push(sym)
      continue
    }
    if (seen.has(sym)) continue
    if (list.length >= maxCount) {
      capped = true
      break
    }
    seen.add(sym)
    list.push(sym)
    added.push(sym)
  }

  return { next: formatCustomSymbols(list), added, invalid, capped }
}
