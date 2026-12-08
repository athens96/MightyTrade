import { useMemo, useState } from 'react'
import type { TearSheet } from '../../api/quant'
import {
  TEARSHEET_METRICS,
  buildTearsheetHtml,
  downloadTearsheetHtml,
  formatTearMetric,
  monthHeatColor,
  printTearsheetHtml,
} from '../../lib/tearsheet'
import { scale } from './svg'

interface Props {
  tearsheet?: TearSheet | null
  title: string
  subtitle?: string
  compact?: boolean
}

function UnderwaterSvg({ points }: { points: { date: string; drawdown_pct: number }[] }) {
  const [hoverIdx, setHoverIdx] = useState<number | null>(null)
  if (points.length < 2) {
    return <p className="muted small">수중 낙폭 차트를 그리기 위한 시계열 데이터가 아직 부족합니다.</p>
  }
  const W = 560
  const H = 150
  const padL = 42
  const padR = 12
  const padT = 12
  const padB = 22
  const minDd = Math.min(-1, ...points.map((p) => p.drawdown_pct))
  const sx = scale(0, points.length - 1, padL, W - padR)
  const sy = scale(minDd, 0, H - padB, padT)
  const y0 = sy(0)

  const linePts = points.map((p, i) => `${sx(i).toFixed(1)},${sy(p.drawdown_pct).toFixed(1)}`).join(' ')
  const areaPts = `${padL},${y0.toFixed(1)} ${linePts} ${(W - padR).toFixed(1)},${y0.toFixed(1)}`
  const midDd = minDd / 2
  const cur = hoverIdx !== null && points[hoverIdx] ? points[hoverIdx] : points[points.length - 1]

  return (
    <div className="ts-chart-box">
      <div className="ts-chart-head">
        <span className="small" title="고점 대비 얼마나 빠져 있는지(물속에 잠긴 깊이)를 보여줍니다. 0% 선에 빨리 돌아올수록 회복력이 좋은 전략입니다.">
          <b>🌊 수중 낙폭 차트 (Underwater Drawdown)</b>
        </span>
        <span className="small muted">
          {cur.date} · <b className="down">{cur.drawdown_pct.toFixed(2)}%</b>
        </span>
      </div>
      <svg
        viewBox={`0 0 ${W} ${H}`}
        className="ts-svg"
        onMouseLeave={() => setHoverIdx(null)}
        onMouseMove={(e) => {
          const r = e.currentTarget.getBoundingClientRect()
          const frac = (e.clientX - r.left) / Math.max(1, r.width)
          const idx = Math.round(((frac * W - padL) / (W - padL - padR)) * (points.length - 1))
          setHoverIdx(Math.max(0, Math.min(points.length - 1, idx)))
        }}
      >
        {[0, midDd, minDd].map((lv, i) => (
          <g key={i}>
            <line x1={padL} x2={W - padR} y1={sy(lv)} y2={sy(lv)} stroke="#232931" strokeDasharray={i === 0 ? undefined : '3 3'} />
            <text x={padL - 5} y={sy(lv) + 3} textAnchor="end" fontSize="9" fill="#8b949e">
              {lv.toFixed(0)}%
            </text>
          </g>
        ))}
        <polygon points={areaPts} fill="rgba(229, 72, 77, 0.25)" />
        <polyline points={linePts} fill="none" stroke="#e5484d" strokeWidth="1.5" />
        {hoverIdx !== null && points[hoverIdx] && (
          <line
            x1={sx(hoverIdx)}
            x2={sx(hoverIdx)}
            y1={padT}
            y2={H - padB}
            stroke="#8b949e"
            strokeDasharray="2 2"
          />
        )}
        <text x={padL} y={H - 5} fontSize="9" fill="#8b949e">{points[0].date}</text>
        <text x={W - padR} y={H - 5} textAnchor="end" fontSize="9" fill="#8b949e">{points[points.length - 1].date}</text>
      </svg>
    </div>
  )
}

function RollingSvg({
  windowSize,
  series,
}: {
  windowSize: number
  series: { date: string; sharpe: number | null; volatility_pct: number | null }[]
}) {
  const [metric, setMetric] = useState<'sharpe' | 'volatility_pct'>('sharpe')
  const [hoverIdx, setHoverIdx] = useState<number | null>(null)
  const valid = useMemo(
    () => series.filter((s) => s[metric] !== null && Number.isFinite(s[metric] as number)),
    [series, metric],
  )
  if (valid.length < 2) {
    return (
      <div className="ts-chart-box">
        <div className="ts-chart-head">
          <span className="small"><b>📈 롤링 샤프 · 변동성</b></span>
        </div>
        <p className="muted small">롤링 지표를 계산하기 위한 기간 데이터가 아직 충분하지 않습니다.</p>
      </div>
    )
  }
  const W = 560
  const H = 150
  const padL = 42
  const padR = 12
  const padT = 12
  const padB = 22
  const vals = valid.map((p) => p[metric] as number)
  const lo = Math.min(...vals, metric === 'sharpe' ? 0 : 0)
  const hi = Math.max(...vals, metric === 'sharpe' ? 1 : 10)
  const sx = scale(0, valid.length - 1, padL, W - padR)
  const sy = scale(lo, hi === lo ? lo + 1 : hi, H - padB, padT)
  const linePts = valid.map((p, i) => `${sx(i).toFixed(1)},${sy(p[metric] as number).toFixed(1)}`).join(' ')
  const cur = hoverIdx !== null && valid[hoverIdx] ? valid[hoverIdx] : valid[valid.length - 1]
  const curVal = cur[metric] as number
  const stroke = metric === 'sharpe' ? '#4fc3f7' : '#f5a623'

  return (
    <div className="ts-chart-box">
      <div className="ts-chart-head">
        <span
          className="small"
          title={`최근 ${windowSize}개 봉 구간마다 샤프 지수(위험 대비 수익)와 변동성이 어떻게 변했는지 추적합니다. 한 시기에만 반짝한 전략인지 꾸준히 안정적인지 확인할 수 있습니다.`}
        >
          <b>📈 롤링 {metric === 'sharpe' ? '샤프 지수' : '연 변동성'} ({windowSize}봉)</b>
        </span>
        <div className="tabs">
          <button type="button" className={metric === 'sharpe' ? 'active small' : 'small'} onClick={() => setMetric('sharpe')}>
            롤링 샤프
          </button>
          <button type="button" className={metric === 'volatility_pct' ? 'active small' : 'small'} onClick={() => setMetric('volatility_pct')}>
            롤링 변동성
          </button>
        </div>
        <span className="small muted">
          {cur.date} · <b style={{ color: stroke }}>{metric === 'sharpe' ? curVal.toFixed(2) : `${curVal.toFixed(1)}%`}</b>
        </span>
      </div>
      <svg
        viewBox={`0 0 ${W} ${H}`}
        className="ts-svg"
        onMouseLeave={() => setHoverIdx(null)}
        onMouseMove={(e) => {
          const r = e.currentTarget.getBoundingClientRect()
          const frac = (e.clientX - r.left) / Math.max(1, r.width)
          const idx = Math.round(((frac * W - padL) / (W - padL - padR)) * (valid.length - 1))
          setHoverIdx(Math.max(0, Math.min(valid.length - 1, idx)))
        }}
      >
        {[hi, (hi + lo) / 2, lo].map((lv, i) => (
          <g key={i}>
            <line x1={padL} x2={W - padR} y1={sy(lv)} y2={sy(lv)} stroke="#232931" strokeDasharray="3 3" />
            <text x={padL - 5} y={sy(lv) + 3} textAnchor="end" fontSize="9" fill="#8b949e">
              {metric === 'sharpe' ? lv.toFixed(1) : `${lv.toFixed(0)}%`}
            </text>
          </g>
        ))}
        {metric === 'sharpe' && lo < 0 && hi > 0 && (
          <line x1={padL} x2={W - padR} y1={sy(0)} y2={sy(0)} stroke="#484f58" strokeWidth="1" />
        )}
        <polyline points={linePts} fill="none" stroke={stroke} strokeWidth="1.6" />
        {hoverIdx !== null && valid[hoverIdx] && (
          <line x1={sx(hoverIdx)} x2={sx(hoverIdx)} y1={padT} y2={H - padB} stroke="#8b949e" strokeDasharray="2 2" />
        )}
        <text x={padL} y={H - 5} fontSize="9" fill="#8b949e">{valid[0].date}</text>
        <text x={W - padR} y={H - 5} textAnchor="end" fontSize="9" fill="#8b949e">{valid[valid.length - 1].date}</text>
      </svg>
    </div>
  )
}

export default function TearSheetPanel({ tearsheet, title, subtitle, compact = false }: Props) {
  const [open, setOpen] = useState(!compact)
  const [actionFeedback, setActionFeedback] = useState<'saved' | 'printed' | null>(null)
  if (!tearsheet) return null
  const m = tearsheet.metrics ?? {}
  const mr = tearsheet.monthly_returns
  const dds = tearsheet.top_drawdowns ?? []

  const flashAction = (kind: 'saved' | 'printed') => {
    setActionFeedback(kind)
    setTimeout(() => setActionFeedback((cur) => (cur === kind ? null : cur)), 2500)
  }

  const exportHtml = () => {
    const html = buildTearsheetHtml({ title, subtitle, tearsheet })
    downloadTearsheetHtml(title, html)
    flashAction('saved')
  }

  const printReport = () => {
    const html = buildTearsheetHtml({ title, subtitle, tearsheet })
    printTearsheetHtml(html)
    flashAction('printed')
  }

  return (
    <section className="panel tearsheet-panel">
      <div className="account-head" style={{ flexWrap: 'wrap', gap: 8 }}>
        <h4 style={{ margin: 0 }} title="QuantStats 방식의 전문가 성과 티어시트: 꼬리위험(VaR·CVaR), 벤치마크 알파/베타, 월별 수익률 히트맵, 최악 5대 낙폭 구간을 한눈에 점검합니다">
          📑 전문가 성과 티어시트 (QuantStats Tear-Sheet)
        </h4>
        <div className="spacer" />
        <button
          type="button"
          className="small"
          title="현재 전략·봇의 전체 성과 지표, 월별 수익률 달력, 최악 5대 낙폭 표를 독립 HTML 파일로 내려받습니다"
          onClick={exportHtml}
        >
          {actionFeedback === 'saved' ? '✓ HTML 저장됨' : '📄 HTML 리포트 저장'}
        </button>
        <button
          type="button"
          className="small"
          title="인쇄 또는 PDF 저장에 최적화된 깔끔한 성과 리포트 인쇄 창을 엽니다"
          onClick={printReport}
        >
          {actionFeedback === 'printed' ? '✓ 인쇄 창 열림' : '🖨️ 인쇄 / PDF'}
        </button>
        {compact && (
          <button type="button" className="small" onClick={() => setOpen((v) => !v)}>
            {open ? '접기 ▲' : '상세 펼치기 ▼'}
          </button>
        )}
      </div>

      {/* Advanced QuantStats risk / tail / capture strip */}
      <div className="ts-metrics-grid">
        {TEARSHEET_METRICS.map((def) => {
          const val = m[def.key]
          const tone =
            val === null || val === undefined
              ? ''
              : def.key === 'alpha_pct'
                ? val > 0 ? 'up' : val < 0 ? 'down' : ''
                : def.key === 'var_95_pct' || def.key === 'cvar_95_pct'
                  ? val < -3 ? 'down' : ''
                  : def.key === 'down_capture_pct'
                    ? val < 85 ? 'up' : val > 105 ? 'down' : ''
                    : def.key === 'up_capture_pct'
                      ? val >= 100 ? 'up' : ''
                      : ''
          return (
            <div key={def.key} className="ts-metric-card" title={def.help}>
              <span className="muted small">{def.label} ⓘ</span>
              <b className={tone}>{formatTearMetric(val, def.kind)}</b>
            </div>
          )
        })}
      </div>

      {open && (
        <>
          <div className="ts-charts-grid">
            <UnderwaterSvg points={tearsheet.underwater ?? []} />
            <RollingSvg windowSize={tearsheet.rolling?.window ?? 60} series={tearsheet.rolling?.series ?? []} />
          </div>

          {/* Monthly / Yearly Heatmap Calendar */}
          {mr && mr.years.length > 0 && (
            <div className="ts-section">
              <div className="account-head" style={{ marginBottom: 6 }}>
                <h5 style={{ margin: 0 }} title="어느 해, 어느 달에 수익이 잘 나고 어느 달에 약했는지 계절성과 연도별 편차를 달력처럼 확인합니다">
                  🗓️ 월별 · 연도별 수익률 히트맵
                </h5>
                <span className="small muted">
                  수익 마감 {mr.positive_months}/{mr.total_months}개월 (
                  {mr.total_months ? ((mr.positive_months / mr.total_months) * 100).toFixed(0) : 0}%)
                  {mr.best_month && <> · 최고 <b className="up">{mr.best_month.ym} (+{mr.best_month.pct.toFixed(1)}%)</b></>}
                  {mr.worst_month && <> · 최악 <b className="down">{mr.worst_month.ym} ({mr.worst_month.pct.toFixed(1)}%)</b></>}
                </span>
              </div>
              <div className="trades-wrap">
                <table className="ts-heatmap-table">
                  <thead>
                    <tr>
                      <th>연도</th>
                      {Array.from({ length: 12 }, (_, i) => (
                        <th key={i}>{i + 1}월</th>
                      ))}
                      <th>연간</th>
                    </tr>
                  </thead>
                  <tbody>
                    {mr.years.map((row) => (
                      <tr key={row.year}>
                        <th>{row.year}</th>
                        {row.months.map((v, idx) => (
                          <td
                            key={idx}
                            style={{ backgroundColor: monthHeatColor(v) }}
                            title={v !== null ? `${row.year}년 ${idx + 1}월 수익률: ${v > 0 ? '+' : ''}${v.toFixed(2)}%` : '데이터 없음'}
                          >
                            {v === null ? '-' : `${v > 0 ? '+' : ''}${v.toFixed(1)}%`}
                          </td>
                        ))}
                        <td
                          className="ytd"
                          style={{ backgroundColor: monthHeatColor(row.ytd_pct) }}
                          title={row.ytd_pct !== null ? `${row.year}년 연간 수익률: ${row.ytd_pct > 0 ? '+' : ''}${row.ytd_pct.toFixed(2)}%` : ''}
                        >
                          <b>{row.ytd_pct === null ? '-' : `${row.ytd_pct > 0 ? '+' : ''}${row.ytd_pct.toFixed(1)}%`}</b>
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            </div>
          )}

          {/* Top-5 Worst Drawdowns */}
          <div className="ts-section">
            <h5 style={{ margin: '0 0 6px' }} title="과거 가장 힘들었던 상위 5번의 하락 구간입니다. 최대 낙폭과 전고점을 회복하기까지 버텨야 했던 실제 일수를 보여줍니다.">
              ⚠️ 최악 5대 낙폭 구간 (Top-5 Drawdowns)
            </h5>
            {dds.length === 0 ? (
              <p className="muted small">기록된 유의미한 낙폭 구간이 없습니다.</p>
            ) : (
              <div className="trades-wrap">
                <table className="trades left-first">
                  <thead>
                    <tr>
                      <th>순위</th>
                      <th>고점(하락 시작)</th>
                      <th>최저점(바닥)</th>
                      <th>전고점 회복일</th>
                      <th>최대 낙폭</th>
                      <th>하락 기간</th>
                      <th>총 회복 기간</th>
                    </tr>
                  </thead>
                  <tbody>
                    {dds.map((d) => (
                      <tr key={d.rank}>
                        <td>#{d.rank}</td>
                        <td>{d.start_date}</td>
                        <td>{d.valley_date}</td>
                        <td>{d.recovery_date ?? <span className="warn-text">진행 중(미회복)</span>}</td>
                        <td className="down"><b>{d.depth_pct.toFixed(2)}%</b></td>
                        <td>{d.days_to_valley.toLocaleString()}일</td>
                        <td>{d.days_total.toLocaleString()}일</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
          </div>
        </>
      )}
    </section>
  )
}
