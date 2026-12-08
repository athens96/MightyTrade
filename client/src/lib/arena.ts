import type { ArenaResult, ArenaRow, ArenaSortKey } from '../api/quant'

export type ArenaFilter = 'all' | 'swing' | 'daytrade' | 'daily' | 'keep'

export const ARENA_COLORS = [
  '#4fc3f7',
  '#56d364',
  '#f5a623',
  '#d2a8ff',
  '#ff7b72',
  '#79c0ff',
]

export const ARENA_SORT_LABELS: Record<ArenaSortKey, string> = {
  sharpe: '샤프 지수 (위험 대비 수익)',
  total_return_pct: '총 수익률',
  cagr_pct: '연평균 수익률 (CAGR)',
  calmar: '칼마 지수 (낙폭 대비 수익)',
  sortino: '소르티노 지수',
  mdd_pct: '최대 낙폭 (방어력 순)',
  win_rate_pct: '승률',
  profit_factor: '손익비',
}

export function filterArenaRows(rows: ArenaRow[], filter: ArenaFilter): ArenaRow[] {
  return rows.filter((r) => {
    if (filter === 'swing') return r.category === 'swing'
    if (filter === 'daytrade') return r.category === 'daytrade'
    if (filter === 'daily') return r.timeframe === '1d'
    if (filter === 'keep') return !r.error && r.risk_audit?.verdict === 'PASS'
    return true
  })
}

export function sortArenaRows(rows: ArenaRow[], sortBy: ArenaSortKey, asc = false): ArenaRow[] {
  const dir = asc ? 1 : -1
  const valOf = (r: ArenaRow): number | null => {
    if (r.error || !r.metrics) return null
    const raw = r.metrics[sortBy]
    return typeof raw === 'number' && Number.isFinite(raw) ? raw : null
  }
  return [...rows].sort((a, b) => {
    const va = valOf(a)
    const vb = valOf(b)
    if (va === null && vb === null) return a.strategy.localeCompare(b.strategy)
    if (va === null) return 1
    if (vb === null) return -1
    if (va !== vb) return (va - vb) * dir
    return a.rank - b.rank
  })
}

/** 겹쳐보기 비교 차트에 기본으로 표시할 상위 일봉 전략 ID 목록을 선정합니다. */
export function defaultOverlayIds(rows: ArenaRow[], maxCount = 4): string[] {
  const dailyOk = rows.filter((r) => !r.error && r.timeframe === '1d' && (r.curve?.length ?? 0) >= 2)
  const source = dailyOk.length > 0 ? dailyOk : rows.filter((r) => !r.error && (r.curve?.length ?? 0) >= 2)
  return source.slice(0, maxCount).map((r) => r.strategy)
}

/** 순위표 행에서 자동매매 봇 생성 창으로 넘길 PREFILL 객체를 만듭니다. */
export function buildArenaBotPrefill(result: ArenaResult, row: ArenaRow) {
  return {
    market: result.market,
    symbol: result.symbol,
    strategy: row.strategy,
    params: row.params,
    risk: result.risk,
    market_timing: result.market_timing,
  }
}

export function gradeClass(verdict?: 'PASS' | 'CAUTION' | 'FAIL'): string {
  if (verdict === 'PASS') return 'pass'
  if (verdict === 'CAUTION') return 'caution'
  return 'fail'
}
