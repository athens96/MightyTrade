import type { Market, WatchItem } from '../api/types'
import { deskPath, deskSections, validSymbol, type DeskSection } from './marketDesk'

const shortcuts = [
  ...deskSections.map(s => ({ name: s.name, to: deskPath(s.id), keywords: s.keywords })),
  { name: '시세와 차트', to: '/', keywords: '호가 주가 차트' },
  { name: '퀀트 랩', to: '/quant', keywords: '종목 발굴 스크리너 백테스트 전략' },
  { name: '실거래 현황', to: '/positions', keywords: '보유종목 보유 수익률 수익율 평가손익 현재가 포지션 실거래봇' },
  { name: '계좌', to: '/account', keywords: '보유 잔고 미체결' },
  { name: '자동매매', to: '/auto', keywords: '봇 모의' },
  { name: '설정', to: '/settings', keywords: '연결 증권사' },
]

const compact = (s: string) => s.toLowerCase().replace(/[\s·]+/g, '')

export function commandPages(query: string) {
  const term = compact(query)
  if (!term) return shortcuts
  return shortcuts.flatMap(page => {
    const title = compact(page.name)
    const rank = title === term ? 0 : title.startsWith(term) ? 1 : title.includes(term) ? 2
      : page.keywords.toLowerCase().split(' ').includes(term) ? 3
      : compact(page.keywords).includes(term) ? 4 : null
    return rank == null ? [] : [{ page, rank }]
  }).sort((a, b) => a.rank - b.rank).map(r => r.page)
}

type View = Exclude<DeskSection, 'macro' | 'briefing'> | 'chart'
const views: Record<string, View> = {
  요약: 'summary', 뉴스: 'summary', 실적: 'summary', 주가: 'summary',
  공시: 'disclosures', 재무: 'disclosures', '공시·재무': 'disclosures', DART: 'disclosures', SEC: 'disclosures',
  비교: 'compare', 차트: 'chart', 호가: 'chart', 계산: 'tools', 알림: 'tools', 조건검색: 'screen',
}

export function stockPage(view: View) {
  if (view === 'chart') return { name: '시세와 차트', to: '/' }
  return { name: deskSections.find(s => s.id === view)!.name, to: deskPath(view) }
}

// The string only selects a read-only destination. A real search result must still be chosen.
export function parseCommand(input: string, active: Market, watch: WatchItem[], override?: Market) {
  const query = input.trim().replace(/\s+/g, ' ')
  const prefix = /^(US|KR) (.+)$/i.exec(query)
  const explicit = prefix?.[1].toUpperCase() === 'US' ? 'US' : prefix ? 'KR' : null
  const text = prefix?.[2] ?? query
  const split = text.lastIndexOf(' ')
  const key = text.slice(split + 1).toUpperCase()
  const isMenu = shortcuts.some(p => compact(p.name) === compact(text))
  const view = !isMenu && split > 0 && Object.hasOwn(views, key) ? views[key] : null
  const term = view ? text.slice(0, split) : text
  const symbol = term.toUpperCase()
  const matches = watch.filter(item => item.symbol.toUpperCase() === symbol || item.name?.toUpperCase() === symbol)
  const guessed: Market = matches.length === 1 ? matches[0].market
    : matches.length > 1 ? active : /^\d[A-Z0-9]{5}$/.test(symbol) ? 'KR'
    : validSymbol('US', symbol) && !validSymbol('KR', symbol) ? 'US' : active
  const market = override ?? explicit ?? (view ? guessed : active)
  return { market, term, view }
}
