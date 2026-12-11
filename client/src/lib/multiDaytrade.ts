import type { Bot, ExtractMode, ScalpCandidate } from '../api/autotrade'
import type { Market } from '../api/types'

export interface MultiStockPick {
  symbol: string
  name: string
  held: boolean
}

export interface MultiBotStockSummary {
  kind: 'picked' | 'locked' | 'daily' | 'intraday'
  badge: string
  label: string
  hint: string
  items: MultiStockPick[]
}

export interface MultiBotStockOptions {
  /** When true (e.g. 시세/차트 봇 목록), drop expired past-day picks, sold ghost entries, and today's blocked/skipped symbols. */
  activeOnly?: boolean
  now?: Date
}

/** Local trading calendar date (`YYYY-MM-DD`) in the market's exchange timezone (KR: KST, US: ET). */
export function marketLocalDate(market: Market, now = new Date()): string {
  const timeZone = market === 'KR' ? 'Asia/Seoul' : 'America/New_York'
  try {
    const parts = new Intl.DateTimeFormat('en-US', {
      timeZone,
      year: 'numeric',
      month: '2-digit',
      day: '2-digit',
    }).formatToParts(now)
    const y = parts.find((p) => p.type === 'year')?.value
    const m = parts.find((p) => p.type === 'month')?.value
    const d = parts.find((p) => p.type === 'day')?.value
    if (y && m && d) return `${y}-${m}-${d}`
  } catch {
    // fallback below
  }
  const offsetMs = market === 'KR' ? 9 * 3600_000 : -5 * 3600_000
  return new Date(now.getTime() + offsetMs).toISOString().slice(0, 10)
}

export function isoToMarketDate(iso: string | null | undefined, market: Market): string | null {
  if (!iso) return null
  const trimmed = iso.trim()
  if (/^\d{4}-\d{2}-\d{2}$/.test(trimmed)) return trimmed
  const ms = Date.parse(trimmed)
  if (!Number.isFinite(ms)) return null
  return marketLocalDate(market, new Date(ms))
}

export function formatMultiStockLabel(item: { symbol: string; name: string }, compact = false): string {
  const name = item.name?.trim()
  if (name && name !== item.symbol) {
    return compact ? name : `${name} (${item.symbol})`
  }
  return item.symbol
}

export function getMultiBotStocks(
  bot: Bot,
  liveCandidates?: ScalpCandidate[],
  opts?: MultiBotStockOptions,
): MultiBotStockSummary {
  const activeOnly = opts?.activeOnly ?? false
  const today = marketLocalDate(bot.market, opts?.now)
  const cands = liveCandidates && liveCandidates.length > 0 ? liveCandidates : (bot.state.last_candidates ?? [])
  const positions = bot.state.positions ?? {}
  const isHeld = (sym: string) => (positions[sym]?.qty ?? 0) > 0

  const stoppedToday = new Set<string>(
    bot.state.stopped_today_date === today
      ? (bot.state.stopped_today ?? []).map((s) => s.trim().toUpperCase()).filter(Boolean)
      : [],
  )

  const candNameBySym = new Map<string, string>()
  for (const c of cands) {
    if (c.symbol && c.name && c.name !== c.symbol) {
      candNameBySym.set(c.symbol.toUpperCase(), c.name)
    }
  }

  const resolveItem = (rawSym: string): MultiStockPick => {
    const symbol = rawSym.trim().toUpperCase()
    const name =
      bot.symbol_names?.[symbol] ||
      candNameBySym.get(symbol) ||
      positions[symbol]?.name ||
      symbol
    return { symbol, name, held: isHeld(symbol) }
  }

  const dedupe = (syms: string[]): MultiStockPick[] => {
    const seen = new Set<string>()
    const out: MultiStockPick[] = []
    for (const s of syms) {
      const up = s.trim().toUpperCase()
      if (!up || seen.has(up)) continue
      if (activeOnly && !isHeld(up) && stoppedToday.has(up)) continue
      seen.add(up)
      out.push(resolveItem(up))
    }
    return out
  }

  // Filter out sold ghost-held rows (and, in activeOnly mode, exited/skipped/blocked rows).
  const activeCandSymbols = (): string[] =>
    cands
      .filter((c) => {
        const sym = c.symbol?.trim().toUpperCase()
        if (!sym) return false
        if (isHeld(sym)) return true
        const wasHeldOnly = Boolean(c.held) || c.extract_reason === '현재 보유 종목'
        if (wasHeldOnly) return false
        if (activeOnly && (c.signal === 'sell' || c.signal === 'skip' || stoppedToday.has(sym))) {
          return false
        }
        return true
      })
      .map((c) => c.symbol)

  if (bot.extractor === 'custom_list') {
    const syms = (bot.custom_symbols && bot.custom_symbols.length > 0)
      ? bot.custom_symbols
      : activeCandSymbols()
    return {
      kind: 'picked',
      badge: '📋 직접 픽',
      label: '📋 직접 픽한 감시 종목',
      hint: '생성·설정 시 직접 지정한 종목들만 집중 감시합니다',
      items: dedupe(syms),
    }
  }

  const effMode: ExtractMode = bot.extract_mode ?? (bot.strategy === 'vol_breakout' ? 'daily' : 'intraday')
  if (effMode === 'once') {
    const locked = bot.locked_symbols && bot.locked_symbols.length > 0
      ? bot.locked_symbols
      : activeCandSymbols()
    const dateNote = bot.locked_at ? ` (${new Date(bot.locked_at).toLocaleDateString('ko-KR')} 고정)` : ''
    return {
      kind: 'locked',
      badge: '📌 고정 종목',
      label: '📌 처음 추출 고정 종목',
      hint: locked.length > 0
        ? `최초 추출한 종목으로 계속 운용합니다${dateNote}`
        : '첫 점검·실행 시 자동으로 추출해 고정됩니다',
      items: dedupe(locked),
    }
  }

  if (effMode === 'daily') {
    const expiredDaily = activeOnly && Boolean(bot.daily_locked_date && bot.daily_locked_date < today)
    const daily = expiredDaily
      ? []
      : bot.daily_locked_symbols && bot.daily_locked_symbols.length > 0
        ? bot.daily_locked_symbols
        : activeCandSymbols()
    return {
      kind: 'daily',
      badge: '📅 오늘 선택',
      label: '📅 오늘 자동 선택된 종목',
      hint: bot.daily_locked_date && daily.length > 0
        ? `${bot.daily_locked_date} 기준 자동 선별 · 내일 장 시작 시 새로 갱신됩니다`
        : '매일 하루 1회 자동 추출해 당일 동안 흔들림 없이 감시합니다',
      items: dedupe(daily),
    }
  }

  const lastScanDate =
    isoToMarketDate(bot.state.last_extract_at, bot.market) ??
    isoToMarketDate(bot.state.last_run_date, bot.market)
  const expiredIntraday = activeOnly && Boolean(lastScanDate && lastScanDate < today)
  const intradaySyms = expiredIntraday ? [] : activeCandSymbols()
  return {
    kind: 'intraday',
    badge: '🔄 자동 선택',
    label: '🔄 자동 선택된 감시 종목',
    hint: '장중 스캔마다 추출 로직 기준으로 후보군이 실시간 갱신됩니다',
    items: dedupe(intradaySyms),
  }
}
