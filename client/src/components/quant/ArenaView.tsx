import { useEffect, useMemo, useState } from 'react'
import { useNavigate } from 'react-router-dom'
import { PREFILL_KEY } from '../../api/autotrade'
import type { ArenaResult, ArenaRow, ArenaSortKey } from '../../api/quant'
import {
  ARENA_COLORS,
  buildArenaBotPrefill,
  defaultOverlayIds,
  filterArenaRows,
  gradeClass,
  sortArenaRows,
  type ArenaFilter,
} from '../../lib/arena'
import { investingUrl } from '../../lib/externalLinks'
import { priceFormatter } from '../chart/format'
import { day } from './BacktestView'
import { scale } from './svg'

interface Props {
  result: ArenaResult
  symbolLabel: string
  onInspect: (strategyId: string) => void
}

function ArenaOverlayChart({
  rows,
  selectedIds,
  benchmarkCurve,
}: {
  rows: ArenaRow[]
  selectedIds: string[]
  benchmarkCurve: { time: number; date: string; return_pct: number }[]
}) {
  const [hoverIdx, setHoverIdx] = useState<number | null>(null)
  const picked = useMemo(
    () =>
      selectedIds
        .map((id, i) => {
          const r = rows.find((x) => x.strategy === id)
          if (!r || !r.curve || r.curve.length < 2) return null
          return { row: r, color: ARENA_COLORS[i % ARENA_COLORS.length] }
        })
        .filter((x): x is { row: ArenaRow; color: string } => x !== null),
    [rows, selectedIds],
  )

  const allSameDaily = picked.length > 0 && picked.every((p) => p.row.timeframe === '1d')
  const showBench = allSameDaily && benchmarkCurve.length >= 2

  const allSeries = [
    ...picked.map((p) => p.row.curve!),
    ...(showBench ? [benchmarkCurve] : []),
  ]
  if (picked.length === 0 || allSeries.length === 0) {
    return (
      <div className="panel">
        <h4>📈 상위 전략 수익률 겹쳐보기</h4>
        <p className="muted small">아래 순위표에서 비교할 전략을 체크하면 수익곡선을 한 차트에서 비교할 수 있습니다.</p>
      </div>
    )
  }

  const allTimes = allSeries.flatMap((s) => s.map((p) => p.time))
  const allRets = allSeries.flatMap((s) => s.map((p) => p.return_pct))
  const tMin = Math.min(...allTimes)
  const tMax = Math.max(...allTimes)
  const rMin = Math.min(0, ...allRets)
  const rMax = Math.max(1, ...allRets)
  const W = 760
  const H = 220
  const padL = 52
  const padR = 16
  const padT = 16
  const padB = 26
  const sx = scale(tMin, tMax === tMin ? tMin + 1 : tMax, padL, W - padR)
  const sy = scale(rMin, rMax === rMin ? rMax + 1 : rMax, H - padB, padT)

  const refCurve = showBench ? benchmarkCurve : picked[0].row.curve!
  const hoverTime = hoverIdx !== null && refCurve[hoverIdx] ? refCurve[hoverIdx].time : null
  const nearest = (curve: { time: number; date: string; return_pct: number }[]) => {
    if (hoverTime === null) return curve[curve.length - 1]
    let best = curve[0]
    let bestDist = Math.abs(best.time - hoverTime)
    for (const pt of curve) {
      const d = Math.abs(pt.time - hoverTime)
      if (d < bestDist) {
        best = pt
        bestDist = d
      }
    }
    return best
  }

  return (
    <div className="panel">
      <div className="account-head" style={{ flexWrap: 'wrap', gap: 8, marginBottom: 6 }}>
        <h4 style={{ margin: 0 }} title="선택한 상위 전략들의 누적 수익률(%)을 같은 출발선(0%)에서 겹쳐 비교합니다">
          📈 상위 전략 수익곡선 겹쳐보기 (최대 6개)
        </h4>
        <span className="muted small">
          {hoverIdx !== null && refCurve[hoverIdx] ? refCurve[hoverIdx].date : '마지막 시점 기준'}
        </span>
      </div>
      <div className="arena-legend">
        {picked.map((p) => {
          const pt = nearest(p.row.curve!)
          return (
            <span key={p.row.strategy} className="arena-legend-item">
              <i style={{ backgroundColor: p.color }} />
              <b>{p.row.name}</b>{' '}
              <span className={pt.return_pct >= 0 ? 'up' : 'down'}>
                {pt.return_pct >= 0 ? '+' : ''}{pt.return_pct.toFixed(1)}%
              </span>
            </span>
          )
        })}
        {showBench && (() => {
          const pt = nearest(benchmarkCurve)
          return (
            <span className="arena-legend-item muted">
              <i style={{ backgroundColor: '#8b949e' }} />
              단순 보유 {pt.return_pct >= 0 ? '+' : ''}{pt.return_pct.toFixed(1)}%
            </span>
          )
        })()}
      </div>
      <svg
        viewBox={`0 0 ${W} ${H}`}
        className="ts-svg"
        onMouseLeave={() => setHoverIdx(null)}
        onMouseMove={(e) => {
          const rect = e.currentTarget.getBoundingClientRect()
          const frac = (e.clientX - rect.left) / Math.max(1, rect.width)
          const idx = Math.round(((frac * W - padL) / (W - padL - padR)) * (refCurve.length - 1))
          setHoverIdx(Math.max(0, Math.min(refCurve.length - 1, idx)))
        }}
      >
        {[rMax, (rMax + rMin) / 2, 0, rMin].map((lv, idx) => (
          <g key={idx}>
            <line
              x1={padL}
              x2={W - padR}
              y1={sy(lv)}
              y2={sy(lv)}
              stroke={lv === 0 ? '#484f58' : '#21262d'}
              strokeDasharray={lv === 0 ? undefined : '3 3'}
            />
            <text x={padL - 6} y={sy(lv) + 3} textAnchor="end" fontSize="10" fill="#8b949e">
              {lv > 0 ? `+${lv.toFixed(0)}%` : `${lv.toFixed(0)}%`}
            </text>
          </g>
        ))}
        {showBench && (
          <polyline
            fill="none"
            stroke="#8b949e"
            strokeWidth="1.3"
            strokeDasharray="4 4"
            points={benchmarkCurve.map((p) => `${sx(p.time).toFixed(1)},${sy(p.return_pct).toFixed(1)}`).join(' ')}
          />
        )}
        {picked.map((p) => (
          <polyline
            key={p.row.strategy}
            fill="none"
            stroke={p.color}
            strokeWidth="2"
            points={p.row.curve!.map((pt) => `${sx(pt.time).toFixed(1)},${sy(pt.return_pct).toFixed(1)}`).join(' ')}
          />
        ))}
        {hoverTime !== null && (
          <line x1={sx(hoverTime)} x2={sx(hoverTime)} y1={padT} y2={H - padB} stroke="#8b949e" strokeDasharray="2 2" />
        )}
        <text x={padL} y={H - 6} fontSize="10" fill="#8b949e">{day(tMin)}</text>
        <text x={W - padR} y={H - 6} textAnchor="end" fontSize="10" fill="#8b949e">{day(tMax)}</text>
      </svg>
    </div>
  )
}

export default function ArenaView({ result, symbolLabel, onInspect }: Props) {
  const navigate = useNavigate()
  const money = priceFormatter(result.market)
  const [filter, setFilter] = useState<ArenaFilter>('all')
  const [sortBy, setSortBy] = useState<ArenaSortKey>(result.sort_by || 'sharpe')
  const [sortAsc, setSortAsc] = useState(false)
  const [selectedIds, setSelectedIds] = useState<string[]>(() => defaultOverlayIds(result.items))

  useEffect(() => {
    setSortBy(result.sort_by || 'sharpe')
    setSortAsc(false)
    setSelectedIds(defaultOverlayIds(result.items))
  }, [result])

  const filtered = useMemo(
    () => sortArenaRows(filterArenaRows(result.items, filter), sortBy, sortAsc),
    [result.items, filter, sortBy, sortAsc],
  )

  const toggleSort = (key: ArenaSortKey) => {
    if (sortBy === key) setSortAsc((v) => !v)
    else {
      setSortBy(key)
      setSortAsc(false)
    }
  }

  const toggleOverlay = (sid: string) => {
    setSelectedIds((prev) =>
      prev.includes(sid) ? prev.filter((x) => x !== sid) : prev.length < 6 ? [...prev, sid] : [...prev.slice(1), sid],
    )
  }

  const createBotFromRow = (row: ArenaRow) => {
    sessionStorage.setItem(PREFILL_KEY, JSON.stringify(buildArenaBotPrefill(result, row)))
    navigate('/auto')
  }

  const fmtPct = (v: number | null | undefined) =>
    v === null || v === undefined ? '-' : `${v > 0 ? '+' : ''}${v.toFixed(1)}%`
  const fmtNum = (v: number | null | undefined) =>
    v === null || v === undefined ? '-' : v.toFixed(2)

  return (
    <>
      <div className="result-head">
        <div className="account-head">
          <h3>🏆 {symbolLabel} ({result.symbol}) · 전 전략 토너먼트 (Strategy Arena)</h3>
          <a
            className="ext-link"
            href={investingUrl(result.market, result.symbol)}
            target="_blank"
            rel="noopener noreferrer"
          >
            Investing ↗
          </a>
        </div>
        <span className="muted">
          {result.period ? `${day(result.period.start)} ~ ${day(result.period.end)} · ` : ''}
          초기 자본 {money(result.capital)} {result.currency} · {result.completed}/{result.total}개 전략 병렬 완료 ({result.elapsed_sec.toFixed(2)}초)
          {result.benchmark?.total_return_pct != null && (
            <> · 단순 보유 <b>{fmtPct(result.benchmark.total_return_pct)}</b> (샤프 {fmtNum(result.benchmark.sharpe)})</>
          )}
        </span>
      </div>

      <div className="stat-tiles" style={{ marginBottom: 12 }}>
        <div className="stat-tile" title="6-Gate 리스크 검열을 모두 통과해 실전 후보로 추천되는 전략 수입니다">
          <span className="muted small">✅ 6-Gate 통과 (KEEP)</span>
          <b className="up">{result.summary.keep}개</b>
        </div>
        <div className="stat-tile" title="일부 경고 항목이 있어 파라미터 점검이나 모의 검증이 더 필요한 전략 수입니다">
          <span className="muted small">⚠️ 조건부 주의</span>
          <b className="warn-text">{result.summary.caution}개</b>
        </div>
        <div className="stat-tile" title="손실 과다, 거래 부족, 벤치마크 대비 부진 등으로 탈락 판정된 전략 수입니다">
          <span className="muted small">🛑 탈락 (KILL)</span>
          <b className="down">{result.summary.kill}개</b>
        </div>
        <div className="stat-tile" title="현재 정렬 기준 1위 전략입니다">
          <span className="muted small">🥇 현재 1위 전략</span>
          <b>{filtered[0]?.name ?? '-'}</b>
        </div>
      </div>

      <ArenaOverlayChart
        rows={result.items}
        selectedIds={selectedIds}
        benchmarkCurve={result.benchmark_curve ?? []}
      />

      <div className="panel" style={{ marginTop: 12 }}>
        <div className="account-head" style={{ flexWrap: 'wrap', gap: 8, marginBottom: 8 }}>
          <h4 style={{ margin: 0 }}>📊 전략 종합 순위표 ({filtered.length}개)</h4>
          <div className="tabs">
            {(
              [
                ['all', '전체'],
                ['keep', '✅ 통과만'],
                ['swing', '스윙 (일봉)'],
                ['daytrade', '단타'],
                ['daily', '일봉만'],
              ] as [ArenaFilter, string][]
            ).map(([k, label]) => (
              <button
                key={k}
                type="button"
                className={filter === k ? 'active small' : 'small'}
                onClick={() => setFilter(k)}
              >
                {label}
              </button>
            ))}
          </div>
        </div>

        <div className="trades-wrap">
          <table className="trades left-first arena-table">
            <thead>
              <tr>
                <th title="체크하면 위 겹쳐보기 차트에 수익곡선을 표시합니다">차트</th>
                <th>순위</th>
                <th>전략</th>
                <th>분류</th>
                <th title="6-Gate 리스크 심사 등급: KEEP(통과), 주의, KILL(탈락)">6-Gate</th>
                <th className="sortable" onClick={() => toggleSort('total_return_pct')}>
                  총 수익률 {sortBy === 'total_return_pct' ? (sortAsc ? '▲' : '▼') : ''}
                </th>
                <th className="sortable" onClick={() => toggleSort('cagr_pct')}>
                  CAGR {sortBy === 'cagr_pct' ? (sortAsc ? '▲' : '▼') : ''}
                </th>
                <th className="sortable" onClick={() => toggleSort('mdd_pct')}>
                  MDD {sortBy === 'mdd_pct' ? (sortAsc ? '▲' : '▼') : ''}
                </th>
                <th className="sortable" onClick={() => toggleSort('sharpe')}>
                  샤프 {sortBy === 'sharpe' ? (sortAsc ? '▲' : '▼') : ''}
                </th>
                <th className="sortable" onClick={() => toggleSort('win_rate_pct')}>
                  승률 {sortBy === 'win_rate_pct' ? (sortAsc ? '▲' : '▼') : ''}
                </th>
                <th className="sortable" onClick={() => toggleSort('profit_factor')}>
                  손익비 {sortBy === 'profit_factor' ? (sortAsc ? '▲' : '▼') : ''}
                </th>
                <th>매매수</th>
                <th>바로 연결</th>
              </tr>
            </thead>
            <tbody>
              {filtered.map((row, i) => {
                const m = row.metrics
                const checked = selectedIds.includes(row.strategy)
                const colorIdx = selectedIds.indexOf(row.strategy)
                return (
                  <tr key={row.strategy}>
                    <td style={{ textAlign: 'center' }}>
                      <input
                        type="checkbox"
                        checked={checked}
                        disabled={!!row.error || !row.curve?.length}
                        title="위 비교 차트에 이 전략 수익곡선을 겹쳐서 표시합니다"
                        onChange={() => toggleOverlay(row.strategy)}
                      />
                    </td>
                    <td>{i + 1}</td>
                    <td style={{ textAlign: 'left' }} title={`${row.theory} — ${row.summary}`}>
                      {colorIdx >= 0 && (
                        <span
                          className="arena-dot"
                          style={{ backgroundColor: ARENA_COLORS[colorIdx % ARENA_COLORS.length] }}
                        />
                      )}
                      <b>{row.name}</b>
                    </td>
                    <td className="small muted">
                      {row.category === 'daytrade' ? '단타' : '스윙'} · {row.timeframe}
                    </td>
                    <td>
                      {row.error ? (
                        <span className="muted small" title={row.error}>건너뜀</span>
                      ) : row.risk_audit ? (
                        <span
                          className={`risk-audit-badge ${gradeClass(row.risk_audit.verdict)}`}
                          title={row.risk_audit.summary}
                        >
                          {row.risk_audit.grade_label}
                        </span>
                      ) : (
                        '-'
                      )}
                    </td>
                    <td className={m?.total_return_pct && m.total_return_pct > 0 ? 'up' : m?.total_return_pct && m.total_return_pct < 0 ? 'down' : ''}>
                      {fmtPct(m?.total_return_pct)}
                    </td>
                    <td className={m?.cagr_pct && m.cagr_pct > 0 ? 'up' : m?.cagr_pct && m.cagr_pct < 0 ? 'down' : ''}>
                      {fmtPct(m?.cagr_pct)}
                    </td>
                    <td className="down">{fmtPct(m?.mdd_pct)}</td>
                    <td><b>{fmtNum(m?.sharpe)}</b></td>
                    <td>{m?.win_rate_pct != null ? `${m.win_rate_pct.toFixed(1)}%` : '-'}</td>
                    <td>{fmtNum(m?.profit_factor)}</td>
                    <td>{m?.trades != null ? `${m.trades}회` : '-'}</td>
                    <td>
                      <div className="arena-row-actions">
                        <button
                          type="button"
                          className="small"
                          disabled={!!row.error}
                          title="이 전략의 상세 백테스트 차트와 티어시트를 바로 열어봅니다"
                          onClick={() => onInspect(row.strategy)}
                        >
                          상세
                        </button>
                        <button
                          type="button"
                          className="small primary"
                          disabled={!!row.error}
                          title="이 전략과 종목 그대로 안전한 모의 자동매매 봇 생성 창을 엽니다"
                          onClick={() => createBotFromRow(row)}
                        >
                          🤖 봇 생성
                        </button>
                      </div>
                    </td>
                  </tr>
                )
              })}
              {filtered.length === 0 && (
                <tr>
                  <td colSpan={13} className="muted" style={{ textAlign: 'center' }}>
                    선택한 필터에 해당하는 전략이 없습니다.
                  </td>
                </tr>
              )}
            </tbody>
          </table>
        </div>
      </div>
    </>
  )
}
