import type { Metrics, TearSheet } from '../api/quant'

export interface TearSheetMetricDef {
  key: keyof Metrics
  label: string
  kind: 'pct' | 'pctSigned' | 'num' | 'ratio'
  help: string
  goodWhen?: 'high' | 'low'
}

/** QuantStats 고급 리스크·벤치마크 지표 목록 (비전공자용 쉬운 한글 해설 포함). */
export const TEARSHEET_METRICS: TearSheetMetricDef[] = [
  {
    key: 'var_95_pct',
    label: 'VaR (95%)',
    kind: 'pctSigned',
    help: '평소 100일 중 가장 안 좋은 하위 5일(5%)에 들어갔을 때 하루에 최소 이만큼은 빠질 수 있다는 위험 경계선입니다. 0%에 가까울수록 안전합니다.',
  },
  {
    key: 'cvar_95_pct',
    label: 'CVaR (기대손실)',
    kind: 'pctSigned',
    help: '최악의 5% 폭락일이 실제로 닥쳤을 때의 평균 일간 손실률입니다. VaR보다 "진짜 큰 폭락이 터졌을 때 얼마나 아픈지"를 더 정확히 보여줍니다.',
  },
  {
    key: 'tail_ratio',
    label: '테일 비율 (Tail)',
    kind: 'ratio',
    help: '상위 5% 급등일 폭 ÷ 하위 5% 급락일 폭. 1.0보다 크면 크게 오르는 날의 힘이 크게 빠지는 날보다 강하다는 뜻입니다.',
  },
  {
    key: 'ulcer_index',
    label: '고통 지수 (Ulcer)',
    kind: 'num',
    help: '전고점을 못 넘고 물려 있는 기간과 깊이를 함께 잰 스트레스 지표입니다. 숫자가 낮을수록 마음 편하게 버틸 수 있는 전략입니다.',
  },
  {
    key: 'kelly_pct',
    label: '켈리 추천 비중',
    kind: 'pct',
    help: '승률과 손익비를 바탕으로 수학적으로 계산한 최적 투자 비중입니다. 실전에서는 보통 계산값의 절반(하프 켈리) 이하로 보수적으로 씁니다.',
  },
  {
    key: 'alpha_pct',
    label: '연 알파 (Alpha)',
    kind: 'pctSigned',
    help: '시장(단순 보유)의 움직임을 감안하고도 전략이 순수 실력으로 연간 얼마나 초과 수익을 냈는지 보여줍니다. 플러스(+)면 시장 대비 실력이 좋습니다.',
  },
  {
    key: 'beta',
    label: '베타 (Beta)',
    kind: 'num',
    help: '시장(단순 보유)이 1% 움직일 때 전략이 평균 몇 % 따라 움직이는지 나타냅니다. 1보다 낮으면 시장 출렁임에 덜 흔들립니다.',
  },
  {
    key: 'up_capture_pct',
    label: '상승장 포착률',
    kind: 'pct',
    help: '시장(단순 보유)이 오르는 날, 전략이 그 상승분의 몇 %를 따라 잡았는지 보여줍니다. 100%에 가깝거나 높을수록 상승장에서 강합니다.',
  },
  {
    key: 'down_capture_pct',
    label: '하락장 포착률',
    kind: 'pct',
    help: '시장(단순 보유)이 떨어지는 날, 전략이 그 하락분의 몇 %만 맞았는지 보여줍니다. 100%보다 낮을수록(음수면 오히려 수익) 하락장 방어력이 뛰어납니다.',
  },
]

export function formatTearMetric(value: number | null | undefined, kind: TearSheetMetricDef['kind']): string {
  if (value === null || value === undefined || !Number.isFinite(value)) return '-'
  switch (kind) {
    case 'pctSigned':
      return `${value > 0 ? '+' : ''}${value.toFixed(2)}%`
    case 'pct':
      return `${value.toFixed(1)}%`
    case 'ratio':
      return `${value.toFixed(2)}x`
    case 'num':
      return value.toFixed(2)
  }
}

/** 월별 수익률 히트맵 셀 배경색 (양수: 상승 붉은빛/초록 대신 앱 톤에 맞춘 에메랄드/레드 대비). */
export function monthHeatColor(pct: number | null): string {
  if (pct === null || !Number.isFinite(pct)) return 'transparent'
  const mag = Math.min(1, Math.abs(pct) / 12)
  const alpha = (0.12 + mag * 0.45).toFixed(2)
  return pct >= 0 ? `rgba(46, 160, 67, ${alpha})` : `rgba(229, 72, 77, ${alpha})`
}

export function escapeHtml(raw: string): string {
  return raw
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;')
}

/** 원클릭 HTML 저장 및 인쇄/PDF용 독립 티어시트 문서를 생성합니다. */
export function buildTearsheetHtml(options: {
  title: string
  subtitle?: string
  tearsheet: TearSheet
  generatedAt?: string
}): string {
  const { title, subtitle, tearsheet } = options
  const generatedAt = options.generatedAt ?? new Date().toISOString().slice(0, 16).replace('T', ' ')
  const m = tearsheet.metrics ?? ({} as Metrics)

  const summaryRows: [string, string][] = [
    ['총 수익률', formatTearMetric(m.total_return_pct, 'pctSigned')],
    ['연평균 수익률 (CAGR)', formatTearMetric(m.cagr_pct, 'pctSigned')],
    ['최대 낙폭 (MDD)', formatTearMetric(m.mdd_pct, 'pctSigned')],
    ['연 변동성', formatTearMetric(m.volatility_pct, 'pct')],
    ['샤프 지수', formatTearMetric(m.sharpe, 'num')],
    ['소르티노 지수', formatTearMetric(m.sortino, 'num')],
    ['칼마 지수', formatTearMetric(m.calmar, 'num')],
    ...TEARSHEET_METRICS.map((d): [string, string] => [d.label, formatTearMetric(m[d.key], d.kind)]),
  ]

  const summaryHtml = summaryRows
    .map(
      ([k, v]) =>
        `<div class="card"><div class="k">${escapeHtml(k)}</div><div class="v">${escapeHtml(v)}</div></div>`,
    )
    .join('')

  const monthHeaders = ['연도', '1월', '2월', '3월', '4월', '5월', '6월', '7월', '8월', '9월', '10월', '11월', '12월', '연간']
    .map((h) => `<th>${h}</th>`)
    .join('')

  const monthRows = (tearsheet.monthly_returns?.years ?? [])
    .map((yr) => {
      const cells = yr.months
        .map((v) => {
          const bg = monthHeatColor(v)
          const txt = v === null ? '-' : `${v > 0 ? '+' : ''}${v.toFixed(1)}%`
          return `<td style="background:${bg}">${txt}</td>`
        })
        .join('')
      const ytd =
        yr.ytd_pct === null ? '-' : `${yr.ytd_pct > 0 ? '+' : ''}${yr.ytd_pct.toFixed(1)}%`
      return `<tr><th>${yr.year}</th>${cells}<td class="ytd" style="background:${monthHeatColor(yr.ytd_pct)}"><b>${ytd}</b></td></tr>`
    })
    .join('')

  const ddRows = (tearsheet.top_drawdowns ?? [])
    .map(
      (d) =>
        `<tr><td>#${d.rank}</td><td>${escapeHtml(d.start_date)}</td><td>${escapeHtml(d.valley_date)}</td><td>${escapeHtml(d.recovery_date ?? '미회복')}</td><td class="down"><b>${d.depth_pct.toFixed(2)}%</b></td><td>${d.days_to_valley}일</td><td>${d.days_total}일</td></tr>`,
    )
    .join('')

  return `<!doctype html>
<html lang="ko">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width,initial-scale=1" />
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none';" />
<title>${escapeHtml(title)} — MightyTrade Tear-Sheet</title>
<style>
  body{font-family:-apple-system,BlinkMacSystemFont,'Apple SD Gothic Neo','Malgun Gothic',sans-serif;background:#0f141a;color:#e6edf3;margin:0;padding:24px;line-height:1.5}
  .wrap{max-width:1040px;margin:0 auto}
  h1{font-size:22px;margin:0 0 4px}
  h2{font-size:15px;margin:24px 0 8px;border-bottom:1px solid #2b3340;padding-bottom:6px;color:#9ecbff}
  .sub{color:#8b949e;font-size:13px;margin-bottom:16px}
  .grid{display:grid;grid-template-columns:repeat(auto-fill,minmax(160px,1fr));gap:10px}
  .card{background:#161b22;border:1px solid #2b3340;border-radius:8px;padding:10px 12px}
  .card .k{font-size:11px;color:#8b949e}
  .card .v{font-size:17px;font-weight:700;margin-top:2px}
  table{width:100%;border-collapse:collapse;font-size:12px;margin-top:6px}
  th,td{border:1px solid #2b3340;padding:6px 8px;text-align:right}
  th{background:#161b22;color:#c9d1d9;text-align:center}
  td.down{color:#ff7b72}
  .footer{margin-top:28px;font-size:11px;color:#8b949e;text-align:right}
  @media print{body{background:#fff;color:#111;padding:10px}.card,th{background:#f6f8fa;color:#111;border-color:#d0d7de}td{border-color:#d0d7de}h2{color:#111;border-color:#d0d7de}}
</style>
</head>
<body>
<div class="wrap">
  <h1>${escapeHtml(title)}</h1>
  <div class="sub">${escapeHtml(subtitle ?? '')} · 생성시각 ${escapeHtml(generatedAt)} UTC</div>
  <h2>핵심 성과 및 리스크 지표 (QuantStats Tear-Sheet)</h2>
  <div class="grid">${summaryHtml}</div>
  <h2>월별 · 연도별 수익률 히트맵</h2>
  <table><thead><tr>${monthHeaders}</tr></thead><tbody>${monthRows || '<tr><td colspan="14" style="text-align:center">월별 데이터가 충분하지 않습니다</td></tr>'}</tbody></table>
  <h2>최악 5대 낙폭 구간 (Top-5 Drawdowns)</h2>
  <table><thead><tr><th>순위</th><th>하락 시작</th><th>최저점(바닥)</th><th>전고점 회복</th><th>최대 낙폭</th><th>바닥까지</th><th>총 회복기간</th></tr></thead><tbody>${ddRows || '<tr><td colspan="7" style="text-align:center">기록된 낙폭 구간이 없습니다</td></tr>'}</tbody></table>
  <div class="footer">MightyTrade QuantStats Tear-Sheet Report</div>
</div>
</body>
</html>`
}

export function downloadTearsheetHtml(title: string, html: string): void {
  const safe = title.replace(/[^a-zA-Z0-9가-힣_-]+/g, '_').slice(0, 60) || 'tearsheet'
  const blob = new Blob([html], { type: 'text/html;charset=utf-8' })
  const url = URL.createObjectURL(blob)
  const a = document.createElement('a')
  a.href = url
  a.download = `${safe}_tearsheet.html`
  document.body.appendChild(a)
  a.click()
  document.body.removeChild(a)
  URL.revokeObjectURL(url)
}

export function printTearsheetHtml(html: string): void {
  if (typeof document === 'undefined' || !document.body) return
  // Use a hidden same-origin iframe instead of window.open(..., 'noopener') which returns null
  // per the HTML spec and silently fails (or gets blocked by popup blockers).
  const iframe = document.createElement('iframe')
  iframe.setAttribute('aria-hidden', 'true')
  iframe.style.position = 'fixed'
  iframe.style.width = '0'
  iframe.style.height = '0'
  iframe.style.border = '0'
  iframe.style.opacity = '0'
  iframe.style.pointerEvents = 'none'

  let printed = false
  let fallbackTimer: ReturnType<typeof setTimeout> | null = null
  const cleanup = () => {
    if (fallbackTimer) {
      clearTimeout(fallbackTimer)
      fallbackTimer = null
    }
    if (iframe.parentNode) iframe.parentNode.removeChild(iframe)
  }
  const triggerPrint = () => {
    if (printed) return
    printed = true
    const win = iframe.contentWindow
    if (!win) {
      cleanup()
      return
    }
    try {
      win.addEventListener?.('afterprint', cleanup, { once: true })
      win.focus()
      win.print()
    } finally {
      setTimeout(cleanup, 60_000)
    }
  }

  iframe.onload = triggerPrint
  iframe.srcdoc = html
  document.body.appendChild(iframe)
  fallbackTimer = setTimeout(triggerPrint, 300)
}
