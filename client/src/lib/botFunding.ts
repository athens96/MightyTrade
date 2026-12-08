import type { Bot, BotCategory, BotFunding, BotMode, BotTrade, OverviewSheetRow } from '../api/autotrade'
import type { Candle, Market } from '../api/types'
import { getMultiBotStocks } from './multiDaytrade'

export type FundingFilter = 'all' | 'real' | 'virtual'

export const isRealMode = (mode: BotMode): boolean => mode === 'live' || mode === 'semi'

export const fundingOf = (mode: BotMode): BotFunding => (isRealMode(mode) ? 'real' : 'virtual')

export const MODE_SHORT_LABEL: Record<BotMode, string> = {
  paper: '🧪 모의',
  semi: '💰 반자동',
  live: '💰 실거래',
}

export const MODE_PLAIN_LABEL: Record<BotMode, string> = {
  paper: '모의 (가상)',
  semi: '승인 후 주문 (실제)',
  live: '실거래 (실제)',
}

export const MODE_DETAIL_LABEL: Record<BotMode, string> = {
  paper: '가상 금액 · 모의투자',
  semi: '실제 금액 · 승인 후 주문(반자동)',
  live: '실제 금액 · 실거래(완전자동)',
}

export function splitByFunding<T extends { mode: BotMode }>(items: readonly T[]): { real: T[]; virtual: T[] } {
  const real: T[] = []
  const virtual: T[] = []
  for (const item of items) {
    if (isRealMode(item.mode)) real.push(item)
    else virtual.push(item)
  }
  return { real, virtual }
}

export function filterByFunding<T extends { mode: BotMode }>(items: readonly T[], filter: FundingFilter): T[] {
  if (filter === 'all') return [...items]
  return items.filter((item) => fundingOf(item.mode) === filter)
}

export function summarizeFundingCapital(bots: readonly Pick<Bot, 'market' | 'capital' | 'enabled'>[]): {
  krw: number
  usd: number
  enabled: number
  text: string
} {
  let krw = 0
  let usd = 0
  let enabled = 0
  for (const b of bots) {
    if (b.market === 'KR') krw += b.capital
    else usd += b.capital
    if (b.enabled) enabled += 1
  }
  const parts: string[] = []
  if (krw > 0) parts.push(`${Math.round(krw).toLocaleString()}원`)
  if (usd > 0) parts.push(`$${usd.toLocaleString(undefined, { maximumFractionDigits: 2 })}`)
  return {
    krw,
    usd,
    enabled,
    text: parts.join(' + '),
  }
}

function csvCell(v: string | number | null | undefined): string {
  const raw = v == null ? '' : String(v)
  if (/[",\r\n]/.test(raw)) return `"${raw.replace(/"/g, '""')}"`
  return raw
}

export function sheetRowsToCsv(rows: readonly OverviewSheetRow[]): string {
  const headers = [
    '자금구분',
    '봇 이름',
    '유형',
    '시장',
    '모드',
    '가동상태',
    '보유현황',
    '배정원금',
    '주식투입금',
    '현금여력',
    '평가자산',
    '손익',
    '수익률(%)',
    '매매횟수',
    '승률(%)',
    '최근실행일',
  ]
  const lines = [headers.map(csvCell).join(',')]
  for (const r of rows) {
    lines.push(
      [
        r.funding === 'real' ? '실제 투자' : '가상 투자',
        r.name,
        r.category,
        r.market,
        MODE_PLAIN_LABEL[r.mode],
        r.enabled ? '가동 중' : '꺼짐',
        r.held_summary || '미보유',
        r.capital,
        r.invested,
        r.cash,
        r.equity,
        r.pnl,
        r.return_pct ?? '',
        r.trades,
        r.win_rate_pct ?? '',
        r.last_run_date ?? '',
      ]
        .map(csvCell)
        .join(','),
    )
  }
  return `\uFEFF${lines.join('\r\n')}`
}

export interface BotMarketStock {
  symbol: string
  name: string
  market: Market
  funding: BotFunding
  held: boolean
  totalQty: number
  avgEntryPrice: number | null
  botCount: number
  enabledCount: number
  botNames: string[]
}

export interface BotSymbolExposure {
  botId: string
  botName: string
  mode: BotMode
  funding: BotFunding
  category: BotCategory
  enabled: boolean
  held: boolean
  qty: number
  entryPrice: number
  lastPrice: number | null
  returnPct: number | null
  trades: BotTrade[]
}

export interface BotChartPriceLine {
  price: number
  color: string
  title: string
  dashed?: boolean
}

export interface BotChartMarker {
  time: number
  position: 'aboveBar' | 'belowBar'
  shape: 'arrowUp' | 'arrowDown' | 'circle'
  color: string
  text?: string
}

function validStockName(name: string | null | undefined, sym: string): string | null {
  const n = name?.trim()
  if (!n || n.toUpperCase() === sym.toUpperCase()) return null
  return n
}

function resolveSymbolName(
  bot: Bot,
  sym: string,
  extraNames?: Readonly<Record<string, string>>,
): string {
  const up = sym.toUpperCase()
  const posName = validStockName(bot.state.positions?.[up]?.name ?? bot.state.positions?.[sym]?.name, up)
  if (posName) return posName
  const mapName = validStockName(bot.symbol_names?.[up] ?? bot.symbol_names?.[sym], up)
  if (mapName) return mapName
  const extra = validStockName(extraNames?.[up] ?? extraNames?.[sym], up)
  if (extra) return extra
  const assetName = validStockName(bot.assets?.find((a) => a.symbol.toUpperCase() === up)?.name, up)
  if (assetName) return assetName
  const candName = validStockName(bot.state.last_candidates?.find((c) => c.symbol.toUpperCase() === up)?.name, up)
  if (candName) return candName
  const pickName = validStockName(bot.state.selected_picks?.find((p) => p.symbol.toUpperCase() === up)?.name, up)
  if (pickName) return pickName
  return up
}

function botTrackedEntries(
  bot: Bot,
  extraNames?: Readonly<Record<string, string>>,
): { symbol: string; name: string; qty: number; entryPrice: number; lastPrice: number | null }[] {
  const out = new Map<string, { symbol: string; name: string; qty: number; entryPrice: number; lastPrice: number | null }>()
  const add = (rawSym: string, qty: number, entryPrice: number, lastPrice: number | null, nameHint?: string) => {
    const sym = rawSym.trim().toUpperCase()
    if (!sym || sym.includes(':') || sym.includes(',')) return
    const prev = out.get(sym)
    const name =
      validStockName(nameHint, sym) ||
      validStockName(prev?.name, sym) ||
      resolveSymbolName(bot, sym, extraNames)
    if (!prev || qty > prev.qty) {
      out.set(sym, { symbol: sym, name, qty, entryPrice, lastPrice: lastPrice ?? prev?.lastPrice ?? null })
    } else if (prev && !validStockName(prev.name, sym) && validStockName(name, sym)) {
      out.set(sym, { ...prev, name })
    }
  }

  const isMulti = bot.kind === 'rebalance' || bot.kind === 'rotation' || bot.kind === 'scalp' || bot.kind === 'multi_daytrade'
  if (isMulti) {
    for (const [sym, p] of Object.entries(bot.state.positions ?? {})) {
      if (p.qty > 0) {
        const px = bot.state.last_prices?.[sym] ?? p.entry_price
        add(sym, p.qty, p.entry_price, px > 0 ? px : null, p.name)
      }
    }
    if (bot.kind === 'rebalance') {
      for (const a of bot.assets ?? []) {
        add(a.symbol, 0, 0, bot.state.last_prices?.[a.symbol] ?? null, a.name)
      }
    } else if (bot.kind === 'rotation') {
      for (const p of bot.state.selected_picks ?? []) {
        add(p.symbol, 0, 0, bot.state.last_prices?.[p.symbol] ?? null, p.name)
      }
    } else if (bot.kind === 'multi_daytrade') {
      const picks = getMultiBotStocks(bot)
      for (const it of picks.items) {
        add(it.symbol, 0, 0, bot.state.last_prices?.[it.symbol] ?? null, it.name)
      }
    } else if (bot.kind === 'scalp') {
      for (const s of bot.custom_symbols ?? []) {
        add(s, 0, 0, bot.state.last_prices?.[s] ?? null)
      }
    }
  } else {
    const qty = bot.state.position?.qty ?? 0
    const ep = bot.state.position?.entry_price ?? 0
    const lp = bot.state.last_price ?? null
    add(bot.symbol, qty, ep, lp)
  }

  return [...out.values()]
}

export function collectMarketBotSymbols(
  bots: readonly Bot[],
  market: Market,
  extraNames?: Readonly<Record<string, string>>,
): { real: BotMarketStock[]; virtual: BotMarketStock[] } {
  const buckets: Record<BotFunding, Map<string, {
    symbol: string
    name: string
    totalQty: number
    costBasis: number
    botNames: string[]
    enabledCount: number
  }>> = {
    real: new Map(),
    virtual: new Map(),
  }

  for (const bot of bots) {
    if (bot.market !== market) continue
    const funding = fundingOf(bot.mode)
    const entries = botTrackedEntries(bot, extraNames)
    const map = buckets[funding]
    for (const e of entries) {
      // Only list watching stocks if the bot is enabled or actively holding
      if (e.qty <= 0 && !bot.enabled) continue
      const cur = map.get(e.symbol) ?? {
        symbol: e.symbol,
        name: e.name,
        totalQty: 0,
        costBasis: 0,
        botNames: [],
        enabledCount: 0,
      }
      if (!validStockName(cur.name, cur.symbol) && validStockName(e.name, e.symbol)) {
        cur.name = e.name
      }
      if (e.qty > 0) {
        cur.totalQty += e.qty
        cur.costBasis += e.qty * e.entryPrice
      }
      if (!cur.botNames.includes(bot.name)) cur.botNames.push(bot.name)
      if (bot.enabled) cur.enabledCount += 1
      map.set(e.symbol, cur)
    }
  }

  const finalize = (funding: BotFunding): BotMarketStock[] =>
    [...buckets[funding].values()]
      .map((item) => ({
        symbol: item.symbol,
        name: item.name,
        market,
        funding,
        held: item.totalQty > 0,
        totalQty: item.totalQty,
        avgEntryPrice: item.totalQty > 0 ? item.costBasis / item.totalQty : null,
        botCount: item.botNames.length,
        enabledCount: item.enabledCount,
        botNames: item.botNames,
      }))
      .sort((a, b) => {
        if (a.held !== b.held) return a.held ? -1 : 1
        if (b.totalQty !== a.totalQty) return b.totalQty - a.totalQty
        return a.symbol.localeCompare(b.symbol)
      })

  return {
    real: finalize('real'),
    virtual: finalize('virtual'),
  }
}

export function extractBotChartOverlay(
  bots: readonly Bot[],
  market: Market,
  symbol: string,
): { real: BotSymbolExposure[]; virtual: BotSymbolExposure[] } {
  const sym = symbol.trim().toUpperCase()
  const real: BotSymbolExposure[] = []
  const virtual: BotSymbolExposure[] = []

  for (const bot of bots) {
    if (bot.market !== market) continue
    const entries = botTrackedEntries(bot)
    const hit = entries.find((e) => e.symbol === sym)
    const isSingleKind = bot.kind === 'single' || bot.kind === 'dca' || bot.kind === 'webhook'
    const matchingTrades = (bot.state.trades ?? []).filter((t) => {
      if (t.symbol) return t.symbol.trim().toUpperCase() === sym
      return isSingleKind && bot.symbol.trim().toUpperCase() === sym
    })
    if (!hit && matchingTrades.length === 0) continue

    const qty = hit?.qty ?? 0
    const entryPrice = hit?.entryPrice ?? 0
    const lastPrice = hit?.lastPrice ?? null
    const returnPct = qty > 0 && entryPrice > 0 && lastPrice != null && lastPrice > 0
      ? ((lastPrice / entryPrice) - 1) * 100
      : null
    const funding = fundingOf(bot.mode)
    const item: BotSymbolExposure = {
      botId: bot.id,
      botName: bot.name,
      mode: bot.mode,
      funding,
      category: bot.category,
      enabled: bot.enabled,
      held: qty > 0,
      qty,
      entryPrice,
      lastPrice,
      returnPct,
      trades: matchingTrades,
    }
    if (funding === 'real') real.push(item)
    else virtual.push(item)
  }

  const sortExp = (a: BotSymbolExposure, b: BotSymbolExposure) => {
    if (a.held !== b.held) return a.held ? -1 : 1
    if (a.enabled !== b.enabled) return a.enabled ? -1 : 1
    return b.qty - a.qty
  }
  real.sort(sortExp)
  virtual.sort(sortExp)
  return { real, virtual }
}

function dateKeyFromUnix(sec: number): string {
  const d = new Date(sec * 1000)
  const p = (v: number) => String(v).padStart(2, '0')
  return `${d.getUTCFullYear()}-${p(d.getUTCMonth() + 1)}-${p(d.getUTCDate())}`
}

function matchDateToCandleTime(dateStr: string, dateToTime: Map<string, number>, sortedDays: string[]): number | null {
  const day = dateStr.slice(0, 10)
  const exact = dateToTime.get(day)
  if (exact !== undefined) return exact
  // Find earliest candle on or after dateStr (within 5 calendar days for weekend/holiday alignment)
  for (const d of sortedDays) {
    if (d >= day) {
      const diffMs = Date.parse(d) - Date.parse(day)
      if (Number.isFinite(diffMs) && diffMs <= 5 * 86_400_000) {
        return dateToTime.get(d) ?? null
      }
      break
    }
  }
  return null
}

export function buildBotChartArtifacts(
  exposures: { real: readonly BotSymbolExposure[]; virtual: readonly BotSymbolExposure[] },
  candles: readonly Candle[],
  opts: { showReal: boolean; showVirtual: boolean },
): { priceLines: BotChartPriceLine[]; markers: BotChartMarker[] } {
  const priceLines: BotChartPriceLine[] = []
  const markers: BotChartMarker[] = []

  const addEntryLine = (list: readonly BotSymbolExposure[], funding: BotFunding) => {
    const held = list.filter((e) => e.held && e.entryPrice > 0)
    if (!held.length) return
    const totalQty = held.reduce((s, e) => s + e.qty, 0)
    if (totalQty <= 0) return
    const avgEntry = held.reduce((s, e) => s + e.qty * e.entryPrice, 0) / totalQty
    const qtyLabel = Number.isInteger(totalQty) ? totalQty.toLocaleString() : totalQty.toFixed(2)
    priceLines.push({
      price: avgEntry,
      color: funding === 'real' ? '#f0883e' : '#4fc3f7',
      dashed: funding === 'virtual',
      title: funding === 'real' ? `💰 실제 평단 (${qtyLabel}주)` : `🧪 가상 평단 (${qtyLabel}주)`,
    })
  }

  if (opts.showReal) addEntryLine(exposures.real, 'real')
  if (opts.showVirtual) addEntryLine(exposures.virtual, 'virtual')

  if (candles.length > 0) {
    const dateToTime = new Map<string, number>()
    for (const c of candles) {
      const dk = dateKeyFromUnix(c.time)
      if (!dateToTime.has(dk)) dateToTime.set(dk, c.time)
    }
    const sortedDays = [...dateToTime.keys()].sort()

    const addMarkers = (list: readonly BotSymbolExposure[], funding: BotFunding) => {
      const seen = new Set<string>()
      for (const exp of list) {
        for (const t of exp.trades.slice(-15)) {
          const entryT = t.entry_date ? matchDateToCandleTime(t.entry_date, dateToTime, sortedDays) : null
          if (entryT != null) {
            const k = `${funding}:B:${entryT}`
            if (!seen.has(k)) {
              seen.add(k)
              markers.push({
                time: entryT,
                position: 'belowBar',
                shape: 'arrowUp',
                color: funding === 'real' ? '#f0883e' : '#4fc3f7',
                text: funding === 'real' ? '💰실제매수' : '🧪가상매수',
              })
            }
          }
          const exitT = t.exit_date ? matchDateToCandleTime(t.exit_date, dateToTime, sortedDays) : null
          if (exitT != null) {
            const k = `${funding}:S:${exitT}`
            if (!seen.has(k)) {
              seen.add(k)
              markers.push({
                time: exitT,
                position: 'aboveBar',
                shape: 'arrowDown',
                color: funding === 'real' ? '#f85149' : '#79c0ff',
                text: funding === 'real' ? '💰실제매도' : '🧪가상매도',
              })
            }
          }
        }
      }
    }

    if (opts.showReal) addMarkers(exposures.real, 'real')
    if (opts.showVirtual) addMarkers(exposures.virtual, 'virtual')
  }

  return { priceLines, markers }
}
