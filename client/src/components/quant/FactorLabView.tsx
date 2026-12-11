import { useMemo, useState } from 'react'
import type { FactorHorizonReport, FactorValidationResult } from '../../api/quant'
import { priceFormatter } from '../chart/format'

const fmtSigned = (v: number, digits = 2, suffix = '') =>
  `${v > 0 ? '+' : ''}${v.toFixed(digits)}${suffix}`

const verdictTone = (grade: FactorValidationResult['verdict']['grade']) => {
  switch (grade) {
    case 'STRONG':
      return { border: '#26a69a', bg: 'rgba(38, 166, 154, 0.08)' }
    case 'MODERATE':
      return { border: '#f0b429', bg: 'rgba(240, 180, 41, 0.08)' }
    case 'INVERSE':
      return { border: '#7aa2f7', bg: 'rgba(122, 162, 247, 0.08)' }
    default:
      return { border: '#ef5350', bg: 'rgba(239, 83, 80, 0.08)' }
  }
}

function CumRankIcSpark({ report }: { report: FactorHorizonReport }) {
  const pts = report.ic_series
  if (pts.length < 2) {
    return <p className="muted small">시계열 포인트가 적어 그래프를 그릴 수 없습니다.</p>
  }
  const W = 520
  const H = 140
  const P = 12
  const vals = pts.map((p) => p.cum_rank_ic)
  const lo = Math.min(...vals, 0)
  const hi = Math.max(...vals, 0)
  const pad = hi === lo ? 0.1 : (hi - lo) * 0.1
  const minY = lo - pad
  const maxY = hi + pad
  const x = (i: number) => P + (i / (pts.length - 1)) * (W - 2 * P)
  const y = (v: number) => H - P - ((v - minY) / (maxY - minY)) * (H - 2 * P)
  const line = pts
    .map((p, i) => `${i === 0 ? 'M' : 'L'}${x(i).toFixed(1)},${y(p.cum_rank_ic).toFixed(1)}`)
    .join('')
  const last = pts[pts.length - 1]
  const stroke = last.cum_rank_ic >= 0 ? '#26a69a' : '#ef5350'

  return (
    <div>
      <svg
        viewBox={`0 0 ${W} ${H}`}
        style={{ width: '100%', height: 140, display: 'block' }}
        role="img"
        aria-label="누적 RankIC 추이 차트"
      >
        <line
          x1={P}
          x2={W - P}
          y1={y(0)}
          y2={y(0)}
          stroke="var(--border)"
          strokeDasharray="3 3"
        />
        <path d={line} fill="none" stroke={stroke} strokeWidth={2.2} />
        <circle cx={x(pts.length - 1)} cy={y(last.cum_rank_ic)} r={3.5} fill={stroke} />
      </svg>
      <div className="row small muted" style={{ justifyContent: 'space-between', marginTop: 4 }}>
        <span>{pts[0].date}</span>
        <span>
          누적 RankIC{' '}
          <b className={last.cum_rank_ic >= 0 ? 'up' : 'down'}>
            {fmtSigned(last.cum_rank_ic, 3)}
          </b>{' '}
          ({pts.length}회 평가)
        </span>
        <span>{last.date}</span>
      </div>
    </div>
  )
}

export default function FactorLabView({
  result,
  onBacktestSymbol,
}: {
  result: FactorValidationResult
  onBacktestSymbol?: (symbol: string) => void
}) {
  const [selectedH, setSelectedH] = useState<number>(
    result.horizons.find((h) => h.horizon_days === result.primary_horizon_days)?.horizon_days ??
      result.horizons[0]?.horizon_days ??
      5,
  )

  const active = useMemo(
    () =>
      result.horizons.find((h) => h.horizon_days === selectedH) ??
      result.horizons[0],
    [result, selectedH],
  )
  const tone = verdictTone(result.verdict.grade)
  const money = priceFormatter(result.market)

  const maxAbsQ = useMemo(() => {
    if (!active) return 1
    return Math.max(...active.quintiles.map((q) => Math.abs(q.avg_return_pct)), 0.1)
  }, [active])

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
      <div className="result-head">
        <div className="account-head">
          <h3>
            {result.factor.badge} {result.factor.name}
          </h3>
          <span className="badge">{result.market}</span>
          <span className="muted small">
            {result.symbols_used}종목 · {result.eval_dates}회 시점 검증 ({result.date_range.start ?? '-'} ~{' '}
            {result.date_range.end ?? '-'}) · {result.data_source} · {result.elapsed_sec}s
          </span>
        </div>
        <p className="muted small" style={{ margin: '4px 0 0' }}>
          {result.factor.description}
        </p>
      </div>

      {/* Plain-Korean Verdict Card */}
      <div
        className="card"
        style={{
          padding: '12px 16px',
          borderLeft: `4px solid ${tone.border}`,
          background: tone.bg,
        }}
      >
        <div style={{ fontWeight: 700, marginBottom: 4 }}>{result.verdict.label}</div>
        <p className="small" style={{ margin: 0, lineHeight: 1.55 }}>
          {result.verdict.summary_ko}
        </p>
      </div>

      {/* Horizon Selector + Overview Table */}
      <div className="card" style={{ padding: 14 }}>
        <div
          className="row"
          style={{ justifyContent: 'space-between', alignItems: 'center', flexWrap: 'wrap', gap: 8, marginBottom: 10 }}
        >
          <div>
            <b>선행 보유 기간별 예측력 비교</b>{' '}
            <span className="muted small">· 시점 t 점수가 t+H거래일 뒤 수익률을 얼마나 맞췄는지</span>
          </div>
          <div className="tabs">
            {result.horizons.map((h) => (
              <button
                key={h.horizon_days}
                type="button"
                className={active?.horizon_days === h.horizon_days ? 'active' : ''}
                onClick={() => setSelectedH(h.horizon_days)}
              >
                {h.horizon_days}거래일 뒤
              </button>
            ))}
          </div>
        </div>

        <div className="trades-wrap">
          <table className="trades left-first">
            <thead>
              <tr>
                <th>선행 기간</th>
                <th title="점수 순위와 실제 미래 수익률 순위의 상관관계(스피어만). +0.03 이상이면 실전 참고 가치, +0.05 이상이면 우수합니다">
                  RankIC 평균
                </th>
                <th title="RankIC의 꾸준함 점수(평균 ÷ 변동성). 높을수록 시기에 관계없이 안정적으로 먹힌다는 뜻입니다">
                  RankICIR
                </th>
                <th title="평가 시점 중 점수가 높은 종목이 실제로 더 잘 오른(RankIC > 0) 비율입니다">
                  적중률 (%)
                </th>
                <th title="상위 20%(Q5) 평균 수익률에서 하위 20%(Q1) 평균 수익률을 뺀 격차입니다">
                  상위-하위 격차 (Q5-Q1)
                </th>
                <th title="1분위→5분위로 갈수록 수익률이 계단처럼 예쁘게 커지는 정도 (-1 ~ +1, +1에 가까울수록 이상적)">
                  계단 단조성
                </th>
                <th title="매 점검 시점마다 상위 20%(Q5) 종목이 얼마나 새로 바뀌는지(%)입니다. 높을수록 매매 횟수와 수수료가 많아집니다">
                  상위권 회전율
                </th>
              </tr>
            </thead>
            <tbody>
              {result.horizons.map((h) => {
                const isSel = active?.horizon_days === h.horizon_days
                return (
                  <tr
                    key={h.horizon_days}
                    onClick={() => setSelectedH(h.horizon_days)}
                    style={{
                      cursor: 'pointer',
                      background: isSel ? 'rgba(122, 162, 247, 0.12)' : undefined,
                    }}
                  >
                    <td>
                      <b>{h.horizon_days}거래일</b>
                    </td>
                    <td className={h.mean_rank_ic > 0 ? 'up' : h.mean_rank_ic < 0 ? 'down' : ''}>
                      <b>{fmtSigned(h.mean_rank_ic, 4)}</b>
                    </td>
                    <td>{fmtSigned(h.rank_icir, 2)}</td>
                    <td>{h.rank_ic_positive_pct.toFixed(1)}%</td>
                    <td
                      className={
                        h.long_short_spread_pct > 0
                          ? 'up'
                          : h.long_short_spread_pct < 0
                            ? 'down'
                            : ''
                      }
                    >
                      <b>{fmtSigned(h.long_short_spread_pct, 2, '%p')}</b>
                    </td>
                    <td>{fmtSigned(h.monotonicity, 2)}</td>
                    <td>{h.top_quintile_turnover_pct.toFixed(1)}%</td>
                  </tr>
                )
              })}
            </tbody>
          </table>
        </div>
      </div>

      {/* Selected Horizon Deep Dive: Quintile Bars + Cumulative RankIC */}
      {active && (
        <div
          style={{
            display: 'grid',
            gridTemplateColumns: 'repeat(auto-fit, minmax(300px, 1fr))',
            gap: 14,
          }}
        >
          <div className="card" style={{ padding: 14 }}>
            <div style={{ marginBottom: 8 }}>
              <b>📊 점수 5분위별 평균 수익률 ({active.horizon_days}거래일 뒤)</b>
              <div className="muted small">
                점수 하위 20%(Q1) → 상위 20%(Q5)로 갈수록 막대가 오른쪽으로 길어지면 좋은 팩터입니다.
              </div>
            </div>
            <div style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
              {active.quintiles.map((q) => {
                const widthPct = Math.max(4, (Math.abs(q.avg_return_pct) / maxAbsQ) * 100)
                const pos = q.avg_return_pct >= 0
                return (
                  <div key={q.quintile} style={{ display: 'flex', flexDirection: 'column', gap: 3 }}>
                    <div className="row small" style={{ justifyContent: 'space-between' }}>
                      <span>
                        <b>{q.label}</b>{' '}
                        <span className="muted">(승률 {q.win_rate_pct.toFixed(0)}%)</span>
                      </span>
                      <span className={pos ? 'up' : 'down'}>
                        <b>{fmtSigned(q.avg_return_pct, 2, '%')}</b>{' '}
                        <span className="muted">(누적 {fmtSigned(q.cum_return_pct, 1, '%')})</span>
                      </span>
                    </div>
                    <div
                      style={{
                        height: 10,
                        borderRadius: 4,
                        background: 'var(--bg-subtle, rgba(255,255,255,0.06))',
                        overflow: 'hidden',
                      }}
                    >
                      <div
                        style={{
                          width: `${widthPct}%`,
                          height: '100%',
                          borderRadius: 4,
                          background: pos
                            ? q.quintile === 5
                              ? '#26a69a'
                              : 'rgba(38, 166, 154, 0.65)'
                            : '#ef5350',
                        }}
                      />
                    </div>
                  </div>
                )
              })}
            </div>
            <div className="muted small" style={{ marginTop: 10 }}>
              피어슨 IC: <b>{fmtSigned(active.mean_ic, 4)}</b> (ICIR {fmtSigned(active.icir, 2)}) ·
              RankIC t-통계량: <b>{fmtSigned(active.rank_ic_tstat, 2)}</b>
            </div>
          </div>

          <div className="card" style={{ padding: 14 }}>
            <div style={{ marginBottom: 8 }}>
              <b>📈 누적 RankIC 추이 ({active.horizon_days}거래일 기준)</b>
              <div className="muted small">
                선이 우상향으로 꾸준히 올라가면 특정 장세에 반짝한 게 아니라 전 기간 골고루 통했다는 뜻입니다.
              </div>
            </div>
            <CumRankIcSpark report={active} />
          </div>
        </div>
      )}

      {/* Latest Date Concrete Stock Examples */}
      {result.latest_snapshot &&
        (result.latest_snapshot.top5.length > 0 || result.latest_snapshot.bottom5.length > 0) && (
          <div className="card" style={{ padding: 14 }}>
            <div style={{ marginBottom: 8 }}>
              <b>🔍 최근 기준일({result.latest_snapshot.date}) 실제 점수 상위 · 하위 종목 예시</b>
              <span className="muted small"> · 종목을 누르면 바로 백테스트 탭으로 이동합니다</span>
            </div>
            <div
              style={{
                display: 'grid',
                gridTemplateColumns: 'repeat(auto-fit, minmax(260px, 1fr))',
                gap: 12,
              }}
            >
              <div>
                <div className="small up" style={{ fontWeight: 700, marginBottom: 6 }}>
                  상위권 (Q5 후보 TOP 5)
                </div>
                {result.latest_snapshot.top5.map((it) => (
                  <div
                    key={it.symbol}
                    className="row small"
                    style={{
                      justifyContent: 'space-between',
                      padding: '4px 0',
                      borderBottom: '1px solid var(--border)',
                    }}
                  >
                    <span>
                      {onBacktestSymbol ? (
                        <button
                          type="button"
                          className="link"
                          onClick={() => onBacktestSymbol(it.symbol)}
                        >
                          <b>{it.name}</b> ({it.symbol})
                        </button>
                      ) : (
                        <>
                          <b>{it.name}</b> ({it.symbol})
                        </>
                      )}
                    </span>
                    <span>
                      점수 <b>{it.score.toFixed(1)}</b> · <span className="muted">{money(it.price)}</span>
                    </span>
                  </div>
                ))}
              </div>
              <div>
                <div className="small down" style={{ fontWeight: 700, marginBottom: 6 }}>
                  하위권 (Q1 참고 BOTTOM 5)
                </div>
                {result.latest_snapshot.bottom5.map((it) => (
                  <div
                    key={it.symbol}
                    className="row small"
                    style={{
                      justifyContent: 'space-between',
                      padding: '4px 0',
                      borderBottom: '1px solid var(--border)',
                    }}
                  >
                    <span>
                      {onBacktestSymbol ? (
                        <button
                          type="button"
                          className="link"
                          onClick={() => onBacktestSymbol(it.symbol)}
                        >
                          <b>{it.name}</b> ({it.symbol})
                        </button>
                      ) : (
                        <>
                          <b>{it.name}</b> ({it.symbol})
                        </>
                      )}
                    </span>
                    <span>
                      점수 <b>{it.score.toFixed(1)}</b> · <span className="muted">{money(it.price)}</span>
                    </span>
                  </div>
                ))}
              </div>
            </div>
          </div>
        )}
    </div>
  )
}
