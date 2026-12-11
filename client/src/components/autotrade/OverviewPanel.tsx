import { Fragment, useId, useState } from 'react'
import type {
  AutotradeOverview,
  BotCategory,
  BotFunding,
  LedgerGroupSummary,
  OverviewEquityPoint,
  OverviewScorecardItem,
  OverviewScheduleItem,
  OverviewSheetRow,
} from '../../api/autotrade'
import { MOBILE, useMediaQuery } from '../../hooks/useMediaQuery'
import {
  MODE_SHORT_LABEL,
  sheetRowsToCsv,
  splitByFunding,
  type FundingFilter,
} from '../../lib/botFunding'
import ExposureGuardPanel from './ExposureGuardPanel'

const CAT_LABEL: Record<BotCategory, string> = {
  swing: '스윙',
  daytrade: '단타',
  scalp: '스캘핑',
  rebalance: '리밸런싱',
  rotation: '순환매',
  dca: '적립식',
  webhook: '웹훅',
}

const fmtKrw = (v: number) => `${Math.round(v).toLocaleString()}원`
const signedKrw = (v: number) => `${v > 0 ? '+' : v < 0 ? '-' : ''}${Math.round(Math.abs(v)).toLocaleString()}원`
const fmtUsd = (v: number) => `$${v.toLocaleString(undefined, { maximumFractionDigits: 2 })}`
const fmtNative = (market: 'KR' | 'US', v: number) => (market === 'KR' ? fmtKrw(v) : fmtUsd(v))
const signedNative = (market: 'KR' | 'US', v: number) =>
  `${v > 0 ? '+' : v < 0 ? '-' : ''}${fmtNative(market, Math.abs(v))}`
const fmtPct = (v: number | null | undefined) => (v == null ? '-' : `${v > 0 ? '+' : ''}${v.toFixed(2)}%`)
const cls = (v: number | null | undefined) => (!v ? '' : v > 0 ? 'up' : 'down')

const fmtCompactKrw = (v: number) => {
  const abs = Math.abs(v)
  const sign = v < 0 ? '-' : ''
  if (abs >= 100_000_000) return `${sign}${(abs / 100_000_000).toFixed(2)}억`
  if (abs >= 10_000) return `${sign}${Math.round(abs / 10_000).toLocaleString()}만`
  return `${Math.round(v).toLocaleString()}원`
}

function downloadCsv(filename: string, csvContent: string) {
  const blob = new Blob([csvContent], { type: 'text/csv;charset=utf-8;' })
  const url = URL.createObjectURL(blob)
  const a = document.createElement('a')
  a.href = url
  a.download = filename
  document.body.appendChild(a)
  a.click()
  document.body.removeChild(a)
  URL.revokeObjectURL(url)
}

function MarketSplitChips({ group, usdKrwRef }: { group: LedgerGroupSummary; usdKrwRef: number }) {
  const kr = group.by_market?.KR
  const us = group.by_market?.US
  const hasKr = (kr?.bots ?? 0) > 0
  const hasUs = (us?.bots ?? 0) > 0
  if (!hasKr && !hasUs) return null
  return (
    <div className="funding-mkts">
      {hasKr && kr && (
        <span className="funding-mkt-chip" title="국내(KRX) 원화 운용 봇 합계">
          🇰🇷 국내 {kr.bots}개 · 평가 <b>{fmtKrw(kr.equity)}</b> <span className="muted">(원금 {fmtKrw(kr.capital)} · </span>
          <span className={cls(kr.return_pct)}>{fmtPct(kr.return_pct)}</span>
          <span className="muted">)</span>
        </span>
      )}
      {hasUs && us && (
        <span className="funding-mkt-chip" title={`미국(US) 달러 운용 봇 합계 (원화 합산 시 기준환율 ${usdKrwRef.toLocaleString()}원 적용)`}>
          🇺🇸 미국 {us.bots}개 · 평가 <b>{fmtUsd(us.equity)}</b> <span className="muted">(원금 {fmtUsd(us.capital)} · </span>
          <span className={cls(us.return_pct)}>{fmtPct(us.return_pct)}</span>
          <span className="muted">)</span>
        </span>
      )}
    </div>
  )
}

type ChartMetric = 'return' | 'equity'

function FundingChartCard({
  funding,
  series,
  group,
  metric,
}: {
  funding: BotFunding
  series: OverviewEquityPoint[]
  group: LedgerGroupSummary
  metric: ChartMetric
}) {
  const [hover, setHover] = useState<number | null>(null)
  const gradId = useId().replace(/:/g, '')
  const isReal = funding === 'real'
  const stroke = isReal ? '#f0883e' : '#4fc3f7'
  const title = isReal ? '💰 실제 투자 차트' : '🧪 가상 투자 차트'
  const subtitle = isReal ? '실거래 · 반자동 봇 합산' : '모의투자 봇 합산'

  const renderBody = () => {
    if (group.bots === 0) {
      return (
        <p className="muted small funding-chart-empty">
          {isReal
            ? '실제 계좌 자금으로 운용 중인 봇이 아직 없습니다.'
            : '가상 자금으로 운용 중인 모의 봇이 아직 없습니다.'}
        </p>
      )
    }
    if (series.length === 0) {
      return (
        <p className="muted small funding-chart-empty">
          {isReal
            ? '실제 금액 봇의 실행 기록이 쌓이면 실제 투자 자산·수익률 차트가 독립적으로 그려집니다.'
            : '가상 금액 봇의 실행 기록이 쌓이면 가상 투자 자산·수익률 차트가 독립적으로 그려집니다.'}
        </p>
      )
    }
    if (series.length === 1) {
      const pt = series[0]
      return (
        <div className="funding-chart-single">
          <div className="small muted">기준일 <b>{pt.date}</b> · 1일차 스냅샷 (2일 이상 쌓이면 추이 곡선 표시)</div>
          <div className="funding-single-row">
            <span>원금 <b>{fmtKrw(pt.capital_krw)}</b></span>
            <span>평가 <b className={cls(pt.pnl_krw)}>{fmtKrw(pt.equity_krw)}</b></span>
            <span>손익 <b className={cls(pt.pnl_krw)}>{signedKrw(pt.pnl_krw)} ({fmtPct(pt.return_pct)})</b></span>
          </div>
        </div>
      )
    }

    const W = 480
    const H = 132
    const P = 10
    const values = series.map((pt) => (metric === 'return' ? pt.return_pct : pt.equity_krw))
    const baseline = metric === 'return' ? 0 : series[series.length - 1].capital_krw
    const lo = Math.min(...values, baseline)
    const hi = Math.max(...values, baseline)
    const pad = hi === lo ? Math.max(Math.abs(hi) * 0.05, 1) : (hi - lo) * 0.08
    const minY = lo - pad
    const maxY = hi + pad
    const x = (i: number) => P + (i / (series.length - 1)) * (W - 2 * P)
    const y = (v: number) => H - P - ((v - minY) / (maxY - minY)) * (H - 2 * P)

    const linePath = series
      .map((pt, i) => {
        const val = metric === 'return' ? pt.return_pct : pt.equity_krw
        return `${i === 0 ? 'M' : 'L'}${x(i).toFixed(1)},${y(val).toFixed(1)}`
      })
      .join('')
    const areaPath = `${linePath}L${x(series.length - 1).toFixed(1)},${(H - P).toFixed(1)}L${x(0).toFixed(1)},${(H - P).toFixed(1)}Z`

    const h = Math.max(0, Math.min(series.length - 1, hover ?? series.length - 1))
    const cur = series[h]
    const curVal = metric === 'return' ? cur.return_pct : cur.equity_krw

    return (
      <div className="svg-chart">
        <div className="funding-chart-readout small">
          <span className="muted">{cur.date}</span>
          <b className={cls(cur.return_pct)}>{fmtPct(cur.return_pct)}</b>
          <span>평가 <b>{fmtKrw(cur.equity_krw)}</b></span>
          <span className={cls(cur.pnl_krw)}>({signedKrw(cur.pnl_krw)})</span>
        </div>
        <div className="funding-chart-canvas">
          <svg
            className="spark funding-spark"
            viewBox={`0 0 ${W} ${H}`}
            preserveAspectRatio="none"
            role="img"
            aria-label={`${title} (${metric === 'return' ? '수익률' : '평가금액'})`}
            onMouseMove={(e) => {
              const r = e.currentTarget.getBoundingClientRect()
              const rawIdx = Math.round((((e.clientX - r.left) / r.width) * W - P) / ((W - 2 * P) / (series.length - 1)))
              setHover(Math.max(0, Math.min(series.length - 1, rawIdx)))
            }}
            onMouseLeave={() => setHover(null)}
          >
            <defs>
              <linearGradient id={`grad-${gradId}`} x1="0" y1="0" x2="0" y2="1">
                <stop offset="0%" stopColor={stroke} stopOpacity="0.28" />
                <stop offset="100%" stopColor={stroke} stopOpacity="0.02" />
              </linearGradient>
            </defs>
            <line
              x1={P}
              x2={W - P}
              y1={y(baseline)}
              y2={y(baseline)}
              className="axis-zero"
              strokeDasharray="3 3"
            />
            <path d={areaPath} fill={`url(#grad-${gradId})`} />
            <path
              d={linePath}
              fill="none"
              stroke={stroke}
              strokeWidth={isReal ? 2.4 : 2.1}
              strokeDasharray={isReal ? undefined : '5 3'}
            />
            <line x1={x(h)} x2={x(h)} y1={P} y2={H - P} className="crosshair" />
            <circle cx={x(h)} cy={y(curVal)} r={4} fill={stroke} stroke="#111418" strokeWidth={2} />
          </svg>
          <div className="funding-chart-axis small muted">
            <span>최고 {metric === 'return' ? fmtPct(hi) : fmtCompactKrw(hi)}</span>
            <span>{series[0].date} ~ {series[series.length - 1].date} ({series.length}일)</span>
            <span>최저 {metric === 'return' ? fmtPct(lo) : fmtCompactKrw(lo)}</span>
          </div>
        </div>
      </div>
    )
  }

  return (
    <div className={`funding-chart-card ${funding}`}>
      <div className="funding-chart-head">
        <div>
          <b className={isReal ? 'funding-text-real' : 'funding-text-virtual'}>{title}</b>{' '}
          <span className="muted small">· {subtitle}</span>
        </div>
        {group.bots > 0 && (
          <span className={`small ${cls(group.return_pct)}`}>
            <b>{fmtPct(group.return_pct)}</b>
          </span>
        )}
      </div>
      {renderBody()}
    </div>
  )
}

function FundingSheetCard({
  funding,
  rows,
  group,
  usdKrwRef,
  onSelectBot,
}: {
  funding: BotFunding
  rows: OverviewSheetRow[]
  group: LedgerGroupSummary
  usdKrwRef: number
  onSelectBot: (botId: string) => void
}) {
  const isReal = funding === 'real'
  const title = isReal ? '💰 실제 투자 현황 시트' : '🧪 가상 투자 현황 시트'
  const subtitle = isReal
    ? `실거래 · 반자동 봇 ${rows.length}개 (내 증권사 계좌 연동)`
    : `모의투자 봇 ${rows.length}개 (가상 자금 연습·검증)`
  const hasUs = rows.some((r) => r.market === 'US')

  return (
    <div className={`funding-sheet-card ${funding}`}>
      <div className="funding-sheet-head">
        <div>
          <b className={isReal ? 'funding-text-real' : 'funding-text-virtual'}>{title}</b>{' '}
          <span className="muted small">· {subtitle}</span>
        </div>
        {rows.length > 0 && (
          <button
            type="button"
            className="small"
            title={`${isReal ? '실제 투자' : '가상 투자'} 봇 현황 시트를 엑셀(CSV) 파일로 내려받습니다`}
            onClick={() => {
              const stamp = new Date().toISOString().slice(0, 10)
              downloadCsv(`mightytrade_${isReal ? 'real' : 'virtual'}_sheet_${stamp}.csv`, sheetRowsToCsv(rows))
            }}
          >
            ⬇ CSV 저장
          </button>
        )}
      </div>

      {rows.length === 0 ? (
        <p className="muted small" style={{ margin: '6px 0 2px' }}>
          {isReal
            ? '실제 금액(실거래·반자동)으로 운용 중인 봇이 없습니다.'
            : '가상 금액(모의투자)으로 운용 중인 봇이 없습니다.'}
        </p>
      ) : (
        <div className="trades-wrap">
          <table className="trades left-first">
            <thead>
              <tr>
                <th>봇 이름</th>
                <th>상태 · 모드</th>
                <th>보유 종목</th>
                <th>배정 원금</th>
                <th>주식 투입</th>
                <th>평가자산</th>
                <th>손익 (수익률)</th>
                <th>매매 · 승률</th>
                <th>최근 실행</th>
              </tr>
            </thead>
            <tbody>
              {rows.map((r) => {
                const holdTip = r.holdings.length
                  ? r.holdings
                      .map(
                        (h) =>
                          `${h.name}(${h.symbol}): ${h.qty.toLocaleString()}주 · 평단 ${fmtNative(r.market, h.entry_price)} → 현재 ${fmtNative(r.market, h.last_price)} (${fmtPct(h.return_pct)})`,
                      )
                      .join('\n')
                  : '현재 보유 중인 종목 없음'
                return (
                  <tr key={r.bot_id} className={isReal ? 'funding-row-real' : 'funding-row-virtual'}>
                    <td>
                      <button
                        type="button"
                        className="link"
                        title={`${r.name} 상세 화면으로 이동합니다`}
                        onClick={() => onSelectBot(r.bot_id)}
                      >
                        <b>{r.name}</b>
                      </button>{' '}
                      <span className={`cat-badge ${r.category}`}>{CAT_LABEL[r.category]}</span>{' '}
                      <span className="muted small">{r.market === 'KR' ? '🇰🇷' : '🇺🇸'}</span>
                    </td>
                    <td>
                      <span className={`dot ${r.enabled ? 'on' : ''}`} />{' '}
                      <span className={`mode-badge compact ${r.mode}`}>{MODE_SHORT_LABEL[r.mode]}</span>
                      {r.pending_approval_orders > 0 && (
                        <span className="match-badge" title="1클릭 승인 대기 중인 주문이 있습니다">
                          ✋ {r.pending_approval_orders}
                        </span>
                      )}
                      {r.tripped && <span className="warn-badge">🛑 잠금</span>}
                    </td>
                    <td className="small" title={holdTip}>
                      {r.held_summary ? <b>{r.held_summary}</b> : <span className="muted">관망 중</span>}
                    </td>
                    <td>{fmtNative(r.market, r.capital)}</td>
                    <td>{r.invested > 0 ? fmtNative(r.market, r.invested) : <span className="muted">-</span>}</td>
                    <td><b>{fmtNative(r.market, r.equity)}</b></td>
                    <td className={cls(r.pnl)}>
                      <b>{signedNative(r.market, r.pnl)}</b>{' '}
                      <span className="small">({fmtPct(r.return_pct)})</span>
                    </td>
                    <td className="small">
                      {r.trades}회
                      {r.win_rate_pct != null && <span className="muted"> · {r.win_rate_pct}%</span>}
                    </td>
                    <td className="small muted">{r.last_run_date ?? '-'}</td>
                  </tr>
                )
              })}
            </tbody>
            <tfoot>
              <tr className={`funding-sheet-total ${funding}`}>
                <td colSpan={3}>
                  <b>{isReal ? '💰 실제 투자 합계' : '🧪 가상 투자 합계'}</b>
                  {hasUs && (
                    <span className="muted small"> (원화 환산 · 기준 {usdKrwRef.toLocaleString()}원)</span>
                  )}
                </td>
                <td><b>{fmtKrw(group.capital_krw)}</b></td>
                <td><b>{fmtKrw(group.invested_krw)}</b></td>
                <td><b>{fmtKrw(group.equity_krw)}</b></td>
                <td className={cls(group.pnl_krw)}>
                  <b>{signedKrw(group.pnl_krw)}</b>{' '}
                  <span className="small">({fmtPct(group.return_pct)})</span>
                </td>
                <td colSpan={2} className="small muted">
                  가동 {group.enabled}/{group.bots}개
                </td>
              </tr>
            </tfoot>
          </table>
        </div>
      )}
    </div>
  )
}

interface Props {
  overview: AutotradeOverview
  fundingFilter?: FundingFilter
  onChangeFunding?: (next: FundingFilter) => void
  onSelectBot: (botId: string) => void
}

export default function OverviewPanel({
  overview,
  fundingFilter = 'all',
  onChangeFunding,
  onSelectBot,
}: Props) {
  const isMobile = useMediaQuery(MOBILE)
  const [open, setOpen] = useState(() => typeof window === 'undefined' || !window.matchMedia(MOBILE).matches)
  const [tab, setTab] = useState<'summary' | 'scorecard' | 'schedule' | 'exposure'>('summary')
  const [chartMetric, setChartMetric] = useState<ChartMetric>('return')

  const { paper, live, execution, duplicate_symbols: dupes } = overview
  const slip = execution.avg_slippage_bps

  const toggleFunding = (target: 'real' | 'virtual') => {
    if (!onChangeFunding) return
    onChangeFunding(fundingFilter === target ? 'all' : target)
  }

  const showReal = fundingFilter !== 'virtual'
  const showVirtual = fundingFilter !== 'real'

  // Fallback builder in case an older server response lacks live_series/paper_series
  const liveSeries: OverviewEquityPoint[] =
    overview.live_series ??
    overview.combined_equity
      .filter((pt) => pt.live_return_pct != null)
      .map((pt) => {
        const ret = pt.live_return_pct ?? 0
        const eq = Math.round(live.capital_krw * (1 + ret / 100))
        return { date: pt.date, capital_krw: live.capital_krw, equity_krw: eq, pnl_krw: eq - live.capital_krw, return_pct: ret }
      })
  const paperSeries: OverviewEquityPoint[] =
    overview.paper_series ??
    overview.combined_equity
      .filter((pt) => pt.paper_return_pct != null)
      .map((pt) => {
        const ret = pt.paper_return_pct ?? 0
        const eq = Math.round(paper.capital_krw * (1 + ret / 100))
        return { date: pt.date, capital_krw: paper.capital_krw, equity_krw: eq, pnl_krw: eq - paper.capital_krw, return_pct: ret }
      })

  const realSheet = overview.sheets?.real ?? []
  const virtualSheet = overview.sheets?.virtual ?? []
  const splitScorecard = splitByFunding(execution.items)
  const splitUpcoming = splitByFunding(overview.upcoming)

  const liveBreakdown =
    live.live_bots != null || live.semi_bots != null
      ? `완전자동 ${live.live_bots ?? 0} · 반자동 ${live.semi_bots ?? 0}`
      : `반자동·실거래 ${live.bots}개`
  const livePending = live.pending_approvals ?? overview.pending_approvals_count
  const liveTripped = live.tripped ?? 0
  const paperTripped = paper.tripped ?? 0

  const renderRealScoreRow = (it: OverviewScorecardItem) => (
    <tr key={it.bot_id} className="funding-row-real">
      <td>
        <button type="button" className="link" title={`${it.name} 상세 보기`} onClick={() => onSelectBot(it.bot_id)}>
          <b>{it.name}</b>
        </button>{' '}
        <span className={`cat-badge ${it.category}`}>{CAT_LABEL[it.category]}</span>
      </td>
      <td>
        <span className={`mode-badge ${it.mode}`}>{MODE_SHORT_LABEL[it.mode]}</span>
      </td>
      <td className={cls(it.live_return_pct)}>
        <b>{fmtPct(it.live_return_pct)}</b>{' '}
        <span className="muted small">
          ({it.live_trades}회{it.live_win_rate_pct != null ? ` · 승률 ${it.live_win_rate_pct}%` : ''})
        </span>
      </td>
      <td className={cls(it.paper_return_pct)}>
        {fmtPct(it.paper_return_pct)}{' '}
        <span className="muted small">
          ({it.paper_trades}회{it.paper_win_rate_pct != null ? ` · 승률 ${it.paper_win_rate_pct}%` : ''})
        </span>
      </td>
      <td className={cls(it.return_gap_pct)}>
        {it.return_gap_pct != null ? `${it.return_gap_pct > 0 ? '+' : ''}${it.return_gap_pct.toFixed(2)}%p` : '-'}
      </td>
      <td className={it.avg_slippage_bps == null ? 'muted' : it.avg_slippage_bps <= 5 ? 'up' : 'down'}>
        {it.avg_slippage_bps == null
          ? '-'
          : `${it.avg_slippage_bps > 0 ? '+' : ''}${it.avg_slippage_bps.toFixed(1)} bps (${it.fills_count}건)`}
      </td>
    </tr>
  )

  const renderVirtualScoreRow = (it: OverviewScorecardItem) => (
    <tr key={it.bot_id} className="funding-row-virtual">
      <td>
        <button type="button" className="link" title={`${it.name} 상세 보기`} onClick={() => onSelectBot(it.bot_id)}>
          <b>{it.name}</b>
        </button>{' '}
        <span className={`cat-badge ${it.category}`}>{CAT_LABEL[it.category]}</span>
      </td>
      <td>
        <span className={`mode-badge ${it.mode}`}>{MODE_SHORT_LABEL[it.mode]}</span>
      </td>
      <td className={cls(it.paper_return_pct)}>
        <b>{fmtPct(it.paper_return_pct)}</b>
      </td>
      <td>{it.paper_trades}회</td>
      <td>{it.paper_win_rate_pct != null ? `${it.paper_win_rate_pct}%` : '-'}</td>
      <td className="small muted">{it.enabled ? '가동 중' : '대기'}</td>
    </tr>
  )

  const renderScheduleRow = (u: OverviewScheduleItem) => (
    <tr key={u.bot_id} className={u.mode === 'paper' ? 'funding-row-virtual' : 'funding-row-real'}>
      <td>
        <button type="button" className="link" title={`${u.name} 상세 보기`} onClick={() => onSelectBot(u.bot_id)}>
          <b>{u.name}</b>
        </button>{' '}
        <span className="muted small">({u.market})</span>
      </td>
      <td>
        <span className={`dot ${u.enabled ? 'on' : ''}`} /> {u.enabled ? '가동 중' : '대기'}{' '}
        <span className={`mode-badge ${u.mode}`}>{MODE_SHORT_LABEL[u.mode]}</span>
      </td>
      <td className="small">{u.schedule}</td>
      <td>{u.last_run_date ?? '-'}</td>
      <td className="small">
        {u.pending_approval_orders > 0
          ? <span className="up">✋ 승인 대기 {u.pending_approval_orders}건</span>
          : u.tripped
            ? <span className="down">🛑 서킷브레이커 잠금</span>
            : <span className="muted">정상</span>}
      </td>
    </tr>
  )

  return (
    <section className="panel" style={{ marginBottom: 12 }}>
      <div className="account-head" style={{ justifyContent: 'space-between' }}>
        <h3 style={{ margin: 0, fontSize: 15 }}>📊 통합 관제 · 실제 투자 vs 가상 투자 시트·차트</h3>
        {!isMobile && (
          <span className="muted small">
            <b className="funding-text-real">💰 실제 {live.enabled}/{live.bots}</b>
            {' · '}
            <b className="funding-text-virtual">🧪 가상 {paper.enabled}/{paper.bots}</b>
            {overview.pending_approvals_count > 0 && <> · <b className="up">✋ 승인 대기 {overview.pending_approvals_count}건</b></>}
            {overview.tripped_count > 0 && <> · <b className="down">🛑 보호 잠금 {overview.tripped_count}건</b></>}
            {dupes.length > 0 && <> · <b>⚠️ 중복 종목 {dupes.length}건</b></>}
          </span>
        )}
        <div className="spacer" />
        {open && !isMobile && (
          <div className="tabs">
            <button
              type="button"
              className={tab === 'summary' ? 'active' : ''}
              title="실제 투자와 가상 투자의 차트와 현황 시트(표)를 각각 따로 분리해 확인합니다"
              onClick={() => setTab('summary')}
            >
              분리 차트 · 시트
            </button>
            <button
              type="button"
              className={tab === 'scorecard' ? 'active' : ''}
              title="실제 투자 봇의 체결 슬리피지·격차 시트와 가상 투자 봇의 모의 성적표 시트를 따로 확인합니다"
              onClick={() => setTab('scorecard')}
            >
              체결 성적표 ({execution.total_fills}건)
            </button>
            <button
              type="button"
              className={tab === 'schedule' ? 'active' : ''}
              title="실제 투자 봇과 가상 투자 봇의 실행 스케줄을 따로 확인합니다"
              onClick={() => setTab('schedule')}
            >
              실행 스케줄
            </button>
            <button
              type="button"
              className={tab === 'exposure' ? 'active' : ''}
              title="여러 봇의 종목·섹터·총 투자금 합산 노출 현황을 보고 계좌 전체 상한 가드를 설정합니다"
              onClick={() => setTab('exposure')}
            >
              🛡️ 노출 가드{overview.exposure_guard?.config.enabled ? ' (ON)' : ''}
            </button>
          </div>
        )}
        <button
          type="button"
          className="small"
          title={open ? '통합 관제 패널을 접어 개별 봇 화면을 넓게 봅니다' : '실제/가상 분리 차트·시트 패널을 펼칩니다'}
          onClick={() => setOpen((v) => !v)}
        >
          {open ? '접기 ▲' : '펼치기 ▼'}
        </button>
      </div>
      {isMobile && (
        <div className="muted small" style={{ marginTop: 4 }}>
          <b className="funding-text-real">💰 실제 {live.enabled}/{live.bots}</b>
          {' · '}
          <b className="funding-text-virtual">🧪 가상 {paper.enabled}/{paper.bots}</b>
          {overview.pending_approvals_count > 0 && <> · <b className="up">✋ 승인 대기 {overview.pending_approvals_count}건</b></>}
          {overview.tripped_count > 0 && <> · <b className="down">🛑 보호 잠금 {overview.tripped_count}건</b></>}
          {dupes.length > 0 && <> · <b>⚠️ 중복 {dupes.length}건</b></>}
        </div>
      )}
      {open && isMobile && (
        <div className="tabs" style={{ marginTop: 8 }}>
          <button
            type="button"
            className={tab === 'summary' ? 'active' : ''}
            onClick={() => setTab('summary')}
          >
            분리 차트 · 시트
          </button>
          <button
            type="button"
            className={tab === 'scorecard' ? 'active' : ''}
            onClick={() => setTab('scorecard')}
          >
            체결 성적표 ({execution.total_fills}건)
          </button>
          <button
            type="button"
            className={tab === 'schedule' ? 'active' : ''}
            onClick={() => setTab('schedule')}
          >
            실행 스케줄
          </button>
          <button
            type="button"
            className={tab === 'exposure' ? 'active' : ''}
            onClick={() => setTab('exposure')}
          >
            🛡️ 노출 가드{overview.exposure_guard?.config.enabled ? ' (ON)' : ''}
          </button>
        </div>
      )}

      {open && (
        <>
          <div className="funding-split" style={{ marginTop: 10 }}>
            <div
              className={`funding-card real${fundingFilter === 'real' ? ' selected' : ''}`}
              title={`실제 증권사 계좌로 주문하는 실거래·반자동 봇만 따로 집계합니다 (미국 달러는 기준환율 ${overview.usd_krw_ref.toLocaleString()}원으로 환산 합산)`}
            >
              <div className="funding-card-head">
                <div className="funding-card-title">
                  <span className="funding-pill real">💰 실제 금액</span>
                  <span className="small muted">{liveBreakdown} · 가동 <b>{live.enabled}/{live.bots}</b></span>
                </div>
                {onChangeFunding && (
                  <button
                    type="button"
                    className={`small funding-filter-btn real${fundingFilter === 'real' ? ' active' : ''}`}
                    title={fundingFilter === 'real' ? '다시 전체(실제+가상) 봇을 함께 봅니다' : '아래 목록·차트·시트에서 실제 금액 봇만 골라 봅니다'}
                    onClick={() => toggleFunding('real')}
                  >
                    {fundingFilter === 'real' ? '실제만 보는 중 ✓' : '실제 봇만 보기'}
                  </button>
                )}
              </div>

              {live.bots > 0 ? (
                <>
                  <div className="funding-kpi">
                    <b className={cls(live.return_pct)}>{fmtKrw(live.equity_krw)}</b>
                    <span className={`funding-ret ${cls(live.return_pct)}`}>{fmtPct(live.return_pct)}</span>
                  </div>
                  <div className="funding-sub small muted">
                    <span>배정 원금 <b>{fmtKrw(live.capital_krw)}</b></span>
                    <span>실제 손익 <b className={cls(live.pnl_krw)}>{signedKrw(live.pnl_krw)}</b></span>
                    <span>주식 투입 <b>{fmtKrw(live.invested_krw)}</b></span>
                  </div>
                  <MarketSplitChips group={live} usdKrwRef={overview.usd_krw_ref} />
                </>
              ) : (
                <p className="muted small" style={{ margin: '6px 0' }}>
                  실제 계좌 자금으로 운용 중인 봇이 아직 없습니다. 모의 봇에서 전략을 검증한 뒤 <b>반자동</b> 또는 <b>실거래</b>로 전환하면 여기에 별도로 집계됩니다.
                </p>
              )}

              <div className="funding-foot small muted">
                <span title="신호 발생 가격과 실제 증권사 체결가의 평균 차이 (1bp = 0.01%, 음수면 유리한 체결)">
                  실체결 슬리피지:{' '}
                  <b className={slip == null ? '' : slip <= 5 ? 'up' : 'down'}>
                    {slip == null ? '대기' : `${slip > 0 ? '+' : ''}${slip.toFixed(1)} bps`}
                  </b>{' '}
                  ({execution.total_fills}건)
                </span>
                <span>
                  {livePending > 0 ? <b className="up">✋ 승인대기 {livePending}건</b> : '승인대기 0'}
                  {liveTripped > 0 && <> · <b className="down">🛑 잠금 {liveTripped}건</b></>}
                </span>
              </div>
            </div>

            <div
              className={`funding-card virtual${fundingFilter === 'virtual' ? ' selected' : ''}`}
              title={`실제 주문이 나가지 않는 가상(모의) 자금 봇만 따로 집계합니다 (미국 달러는 기준환율 ${overview.usd_krw_ref.toLocaleString()}원으로 환산 합산)`}
            >
              <div className="funding-card-head">
                <div className="funding-card-title">
                  <span className="funding-pill virtual">🧪 가상 금액</span>
                  <span className="small muted">모의투자 · 가동 <b>{paper.enabled}/{paper.bots}</b></span>
                </div>
                {onChangeFunding && (
                  <button
                    type="button"
                    className={`small funding-filter-btn virtual${fundingFilter === 'virtual' ? ' active' : ''}`}
                    title={fundingFilter === 'virtual' ? '다시 전체(실제+가상) 봇을 함께 봅니다' : '아래 목록·차트·시트에서 가상 금액(모의) 봇만 골라 봅니다'}
                    onClick={() => toggleFunding('virtual')}
                  >
                    {fundingFilter === 'virtual' ? '가상만 보는 중 ✓' : '가상 봇만 보기'}
                  </button>
                )}
              </div>

              {paper.bots > 0 ? (
                <>
                  <div className="funding-kpi">
                    <b className={cls(paper.return_pct)}>{fmtKrw(paper.equity_krw)}</b>
                    <span className={`funding-ret ${cls(paper.return_pct)}`}>{fmtPct(paper.return_pct)}</span>
                  </div>
                  <div className="funding-sub small muted">
                    <span>가상 원금 <b>{fmtKrw(paper.capital_krw)}</b></span>
                    <span>가상 손익 <b className={cls(paper.pnl_krw)}>{signedKrw(paper.pnl_krw)}</b></span>
                    <span>가상 투입 <b>{fmtKrw(paper.invested_krw)}</b></span>
                  </div>
                  <MarketSplitChips group={paper} usdKrwRef={overview.usd_krw_ref} />
                </>
              ) : (
                <p className="muted small" style={{ margin: '6px 0' }}>
                  가상 자금으로 테스트 중인 모의 봇이 없습니다. 새 봇을 만들면 안전한 가상 금액(모의투자)으로 시작합니다.
                </p>
              )}

              <div className="funding-foot small muted">
                <span>내 실제 증권사 계좌 잔고와 완전히 분리 계산됩니다</span>
                {paperTripped > 0 && <b className="down">🛑 잠금 {paperTripped}건</b>}
              </div>
            </div>
          </div>

          {dupes.length > 0 && (
            <div className="warn small" style={{ marginTop: 8 }}>
              <b>⚠️ 여러 봇이 같은 종목을 함께 다루고 있습니다:</b>{' '}
              {dupes.map((d, idx) => (
                <span key={`${d.market}:${d.symbol}`}>
                  {idx > 0 && ' / '}
                  <b>{d.symbol}</b>({d.market}){' '}
                  {d.live_conflict ? <b>[실제 계좌 중복 주문 주의]</b> : <span className="muted">[실제·가상 참고]</span>}:{' '}
                  {d.bots.map((b, j) => (
                    <Fragment key={b.id}>
                      {j > 0 && ', '}
                      <button
                        type="button"
                        className="link small"
                        title={`${b.name} (${MODE_SHORT_LABEL[b.mode]}) 봇 상세 화면으로 이동합니다`}
                        onClick={() => onSelectBot(b.id)}
                      >
                        {b.name}
                      </button>
                      <span className={`mode-badge compact ${b.mode}`}>{MODE_SHORT_LABEL[b.mode]}</span>
                    </Fragment>
                  ))}
                </span>
              ))}
            </div>
          )}

          {tab === 'summary' && (
            <div className="funding-viz-stack" style={{ marginTop: 12 }}>
              <div className="funding-section-bar">
                <span className="small">
                  <b>📈 분리 성과 차트</b>{' '}
                  <span className="muted">· 실제 자금과 가상 자금의 기간·축을 분리해 왜곡 없이 보여줍니다</span>
                </span>
                <div className="tabs">
                  <button
                    type="button"
                    className={chartMetric === 'return' ? 'active small' : 'small'}
                    title="각 자금군의 원금 대비 누적 수익률(%) 추이를 봅니다"
                    onClick={() => setChartMetric('return')}
                  >
                    수익률 (%)
                  </button>
                  <button
                    type="button"
                    className={chartMetric === 'equity' ? 'active small' : 'small'}
                    title="각 자금군의 원화 환산 평가자산(원) 추이를 봅니다"
                    onClick={() => setChartMetric('equity')}
                  >
                    평가금액 (원)
                  </button>
                </div>
              </div>

              <div className={`funding-charts-grid${showReal && showVirtual ? '' : ' single'}`}>
                {showReal && (
                  <FundingChartCard funding="real" series={liveSeries} group={live} metric={chartMetric} />
                )}
                {showVirtual && (
                  <FundingChartCard funding="virtual" series={paperSeries} group={paper} metric={chartMetric} />
                )}
              </div>

              <div className="funding-sheets-stack">
                {showReal && (
                  <FundingSheetCard
                    funding="real"
                    rows={realSheet}
                    group={live}
                    usdKrwRef={overview.usd_krw_ref}
                    onSelectBot={onSelectBot}
                  />
                )}
                {showVirtual && (
                  <FundingSheetCard
                    funding="virtual"
                    rows={virtualSheet}
                    group={paper}
                    usdKrwRef={overview.usd_krw_ref}
                    onSelectBot={onSelectBot}
                  />
                )}
              </div>
            </div>
          )}

          {tab === 'scorecard' && (
            <div className="funding-sheets-stack" style={{ marginTop: 10 }}>
              {showReal && (
                <div className="funding-sheet-card real">
                  <div className="funding-sheet-head">
                    <div>
                      <b className="funding-text-real">💰 실제 투자 체결 성적표</b>{' '}
                      <span className="muted small">· 실거래·반자동 봇 ({splitScorecard.real.length}개)</span>
                    </div>
                  </div>
                  <div className="trades-wrap">
                    <table className="trades left-first">
                      <thead>
                        <tr>
                          <th>봇 이름</th>
                          <th>자금 구분</th>
                          <th>실제 수익률</th>
                          <th>모의 참고 수익률</th>
                          <th>실제-가상 격차</th>
                          <th>평균 체결 슬리피지</th>
                        </tr>
                      </thead>
                      <tbody>
                        {splitScorecard.real.map(renderRealScoreRow)}
                        {splitScorecard.real.length === 0 && (
                          <tr>
                            <td colSpan={6} className="muted">실제 금액(실거래·반자동) 봇이 없습니다.</td>
                          </tr>
                        )}
                      </tbody>
                    </table>
                  </div>
                </div>
              )}

              {showVirtual && (
                <div className="funding-sheet-card virtual">
                  <div className="funding-sheet-head">
                    <div>
                      <b className="funding-text-virtual">🧪 가상 투자 모의 성적표</b>{' '}
                      <span className="muted small">· 모의투자 봇 ({splitScorecard.virtual.length}개)</span>
                    </div>
                  </div>
                  <div className="trades-wrap">
                    <table className="trades left-first">
                      <thead>
                        <tr>
                          <th>봇 이름</th>
                          <th>자금 구분</th>
                          <th>가상(모의) 수익률</th>
                          <th>매매 횟수</th>
                          <th>승률</th>
                          <th>가동 상태</th>
                        </tr>
                      </thead>
                      <tbody>
                        {splitScorecard.virtual.map(renderVirtualScoreRow)}
                        {splitScorecard.virtual.length === 0 && (
                          <tr>
                            <td colSpan={6} className="muted">가상 금액(모의투자) 봇이 없습니다.</td>
                          </tr>
                        )}
                      </tbody>
                    </table>
                  </div>
                </div>
              )}
            </div>
          )}

          {tab === 'schedule' && (
            <div className="funding-sheets-stack" style={{ marginTop: 10 }}>
              {showReal && (
                <div className="funding-sheet-card real">
                  <div className="funding-sheet-head">
                    <div>
                      <b className="funding-text-real">💰 실제 투자 실행 스케줄</b>{' '}
                      <span className="muted small">· 실거래·반자동 봇 ({splitUpcoming.real.length}개)</span>
                    </div>
                  </div>
                  <div className="trades-wrap">
                    <table className="trades left-first">
                      <thead>
                        <tr>
                          <th>봇 이름</th>
                          <th>상태 · 자금 구분</th>
                          <th>실행 스케줄 규칙</th>
                          <th>최근 실행일</th>
                          <th>알림 상태</th>
                        </tr>
                      </thead>
                      <tbody>
                        {splitUpcoming.real.map(renderScheduleRow)}
                        {splitUpcoming.real.length === 0 && (
                          <tr>
                            <td colSpan={5} className="muted">실제 금액(실거래·반자동) 봇이 없습니다.</td>
                          </tr>
                        )}
                      </tbody>
                    </table>
                  </div>
                </div>
              )}

              {showVirtual && (
                <div className="funding-sheet-card virtual">
                  <div className="funding-sheet-head">
                    <div>
                      <b className="funding-text-virtual">🧪 가상 투자 실행 스케줄</b>{' '}
                      <span className="muted small">· 모의투자 봇 ({splitUpcoming.virtual.length}개)</span>
                    </div>
                  </div>
                  <div className="trades-wrap">
                    <table className="trades left-first">
                      <thead>
                        <tr>
                          <th>봇 이름</th>
                          <th>상태 · 자금 구분</th>
                          <th>실행 스케줄 규칙</th>
                          <th>최근 실행일</th>
                          <th>알림 상태</th>
                        </tr>
                      </thead>
                      <tbody>
                        {splitUpcoming.virtual.map(renderScheduleRow)}
                        {splitUpcoming.virtual.length === 0 && (
                          <tr>
                            <td colSpan={5} className="muted">가상 금액(모의투자) 봇이 없습니다.</td>
                          </tr>
                        )}
                      </tbody>
                    </table>
                  </div>
                </div>
              )}
            </div>
          )}
          {tab === 'exposure' && (
            <ExposureGuardPanel
              initial={overview.exposure_guard}
              showReal={showReal}
              showVirtual={showVirtual}
            />
          )}
        </>
      )}
    </section>
  )
}
