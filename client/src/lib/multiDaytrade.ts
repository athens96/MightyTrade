import type { Bot, ExtractMode, ScalpCandidate } from '../api/autotrade'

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
): MultiBotStockSummary {
  const cands = liveCandidates && liveCandidates.length > 0 ? liveCandidates : (bot.state.last_candidates ?? [])
  const positions = bot.state.positions ?? {}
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
    const held = (positions[symbol]?.qty ?? 0) > 0
    return { symbol, name, held }
  }

  const dedupe = (syms: string[]): MultiStockPick[] => {
    const seen = new Set<string>()
    const out: MultiStockPick[] = []
    for (const s of syms) {
      const up = s.trim().toUpperCase()
      if (!up || seen.has(up)) continue
      seen.add(up)
      out.push(resolveItem(up))
    }
    return out
  }

  if (bot.extractor === 'custom_list') {
    const syms = (bot.custom_symbols && bot.custom_symbols.length > 0)
      ? bot.custom_symbols
      : cands.map((c) => c.symbol)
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
      : cands.map((c) => c.symbol)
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
    const daily = bot.daily_locked_symbols && bot.daily_locked_symbols.length > 0
      ? bot.daily_locked_symbols
      : cands.map((c) => c.symbol)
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

  const intradaySyms = cands.map((c) => c.symbol)
  return {
    kind: 'intraday',
    badge: '🔄 자동 선택',
    label: '🔄 자동 선택된 감시 종목',
    hint: '장중 스캔마다 추출 로직 기준으로 후보군이 실시간 갱신됩니다',
    items: dedupe(intradaySyms),
  }
}
