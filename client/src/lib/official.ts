import type { Annual, FeedError, Filing } from '../api/official'

export const sourceProblems = {
  not_configured: '서버에 제공처 연결 설정이 없습니다. 아래 공식 사이트에서 직접 확인할 수 있습니다.',
  not_found: '이 종목과 일치하는 회사 고유번호를 찾지 못했습니다.',
  rate_limited: '제공처의 조회 한도에 도달했습니다. 잠시 후 다시 확인하세요.',
  busy: '다른 자료를 처리 중입니다. 잠시 후 다시 확인하세요.',
  unavailable: '제공처에서 자료를 받지 못했습니다. 잠시 후 다시 확인하세요.',
} satisfies Record<FeedError, string>

function ratio(amount: number | null, base: number | null) {
  if (amount === null || base === null || base <= 0) return null
  const result = 100 * amount / base
  return Number.isFinite(result) ? result : null
}

interface Metric {
  label: string
  help: string
  unit: 'amount' | 'ratio'
  value: (period: Annual) => number | null
}

export const financialMetrics: Metric[] = [
  { label: '매출', help: '사업으로 벌어들인 총수입입니다.', unit: 'amount', value: p => p.revenue },
  { label: '영업이익', help: '매출에서 원가와 영업비용을 뺀 금액입니다.', unit: 'amount', value: p => p.operating_income },
  { label: '영업이익률', help: '매출 가운데 영업이익으로 남은 비율입니다.', unit: 'ratio', value: p => ratio(p.operating_income, p.revenue) },
  { label: '순이익', help: '이자와 세금 등까지 반영한 최종 이익입니다.', unit: 'amount', value: p => p.net_income },
  { label: '영업 현금흐름', help: '영업활동으로 실제 유입된 현금에서 지출을 뺀 금액입니다.', unit: 'amount', value: p => p.operating_cash_flow },
  { label: '자산', help: '회사가 가진 자산의 합계입니다.', unit: 'amount', value: p => p.assets },
  { label: '부채', help: '회사가 갚아야 할 의무의 합계입니다.', unit: 'amount', value: p => p.liabilities },
  { label: '자본', help: '주주 몫에 해당하는 순자산입니다.', unit: 'amount', value: p => p.equity },
  { label: '부채비율', help: '자본에 비해 부채가 얼마나 되는지 보여줍니다. 자본이 0 이하라면 계산하지 않습니다.', unit: 'ratio', value: p => ratio(p.liabilities, p.equity) },
]

export function yearChange(metric: Metric, periods: Annual[]): string {
  const [current, prior] = periods
  if (!current || !prior) return '—'
  const elapsed = (Date.parse(current.period_end) - Date.parse(prior.period_end)) / 86_400_000
  if (!Number.isFinite(elapsed) || elapsed < 330 || elapsed > 380) return '—'
  const now = metric.value(current)
  const before = metric.value(prior)
  if (now === null || before === null) return '—'
  if (metric.unit === 'amount' && before <= 0) return '—'
  const value = metric.unit === 'ratio' ? now - before : ((now - before) / before) * 100
  if (!Number.isFinite(value)) return '—'
  const rounded = Number(value.toFixed(1))
  return `${rounded > 0 ? '+' : ''}${rounded.toFixed(1)}${metric.unit === 'ratio' ? '%p' : '%'}`
}

export function filterFilings(filings: Filing[], query: string, onlyAmendments: boolean): Filing[] {
  const terms = query.trim().toLowerCase().split(/\s+/)
  return filings.filter(f => {
    if (onlyAmendments && !f.amended) return false
    const text = [f.kind, f.title, f.details, f.filed].join(' ').toLowerCase()
    return terms.every(term => text.includes(term))
  })
}

export function formatBp(change: number | null) {
  if (change === null || !Number.isFinite(change)) return '—'
  const rounded = Number(change.toFixed(1))
  return `${rounded > 0 ? '+' : ''}${rounded.toLocaleString('ko-KR')}bp`
}
