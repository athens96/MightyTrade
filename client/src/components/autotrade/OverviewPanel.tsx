import { Fragment, useState } from 'react'
import type { AutotradeOverview, BotCategory, LedgerGroupSummary } from '../../api/autotrade'
import { MOBILE, useMediaQuery } from '../../hooks/useMediaQuery'
import { filterByFunding, MODE_SHORT_LABEL, splitByFunding, type FundingFilter } from '../../lib/botFunding'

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
const fmtPct = (v: number | null | undefined) => (v == null ? '-' : `${v > 0 ? '+' : ''}${v.toFixed(2)}%`)
const cls = (v: number | null | undefined) => (!v ? '' : v > 0 ? 'up' : 'down')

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

function CombinedReturnChart({
  points,
  fundingFilter,
}: {
  points: AutotradeOverview['combined_equity']
  fundingFilter: FundingFilter
}) {
  const [hover, setHover] = useState<number | null>(null)
  const showReal = fundingFilter !== 'virtual'
  const showVirtual = fundingFilter !== 'real'

  if (points.length < 2) {
    return <p className="muted small">봇 실행 기록이 2일 이상 쌓이면 실제 자금·가상 자금 분리 수익률 곡선이 표시됩니다.</p>
  }
  const W = 640
  const H = 120
  const P = 8
  const vals: number[] = [0]
  for (const pt of points) {
    if (showVirtual && pt.paper_return_pct != null) vals.push(pt.paper_return_pct)
    if (showReal && pt.live_return_pct != null) vals.push(pt.live_return_pct)
  }
  const lo = Math.min(...vals)
  const hi = Math.max(...vals)
  const x = (i: number) => P + (i / (points.length - 1)) * (W - 2 * P)
  const y = (v: number) => (hi === lo ? H / 2 : H - P - ((v - lo) / (hi - lo)) * (H - 2 * P))

  const buildPath = (key: 'paper_return_pct' | 'live_return_pct') => {
    let started = false
    return points
      .map((p, i) => {
        const val = p[key]
        if (val == null) return ''
        const cmd = started ? 'L' : 'M'
        started = true
        return `${cmd}${x(i).toFixed(1)},${y(val).toFixed(1)}`
      })
      .join('')
  }

  const paperPath = showVirtual ? buildPath('paper_return_pct') : ''
  const livePath = showReal ? buildPath('live_return_pct') : ''
  const h = Math.max(0, Math.min(points.length - 1, hover ?? points.length - 1))
  const cur = points[h]

  if (!paperPath && !livePath) {
    return (
      <p className="muted small">
        {fundingFilter === 'real'
          ? '실제 금액(실거래·반자동) 봇의 실행 기록이 쌓이면 실제 수익률 곡선이 표시됩니다.'
          : '가상 금액(모의) 봇의 실행 기록이 쌓이면 가상 수익률 곡선이 표시됩니다.'}
      </p>
    )
  }

  return (
    <div className="svg-chart">
      <div className="small muted" style={{ display: 'flex', gap: 12, flexWrap: 'wrap' }}>
        <span>수익률 추이 · <b>{cur.date}</b></span>
        {showReal && cur.live_return_pct != null && (
          <span>
            <i className="dot on" style={{ background: '#f0883e' }} /> 💰 실제 자금 합산 (실선){' '}
            <b className={cls(cur.live_return_pct)}>{fmtPct(cur.live_return_pct)}</b>
          </span>
        )}
        {showVirtual && cur.paper_return_pct != null && (
          <span>
            <i className="dot on" style={{ background: '#4fc3f7' }} /> 🧪 가상 자금 합산 (점선){' '}
            <b className={cls(cur.paper_return_pct)}>{fmtPct(cur.paper_return_pct)}</b>
          </span>
        )}
      </div>
      <svg
        className="spark"
        viewBox={`0 0 ${W} ${H}`}
        preserveAspectRatio="none"
        role="img"
        aria-label="실제 자금 및 가상 자금 수익률 곡선"
        onMouseMove={(e) => {
          const r = e.currentTarget.getBoundingClientRect()
          setHover(Math.round((((e.clientX - r.left) / r.width) * W - P) / ((W - 2 * P) / (points.length - 1))))
        }}
        onMouseLeave={() => setHover(null)}
      >
        <line x1={P} x2={W - P} y1={y(0)} y2={y(0)} className="axis-zero" />
        {paperPath && <path d={paperPath} fill="none" stroke="#4fc3f7" strokeWidth={2} strokeDasharray="5 3" />}
        {livePath && <path d={livePath} fill="none" stroke="#f0883e" strokeWidth={2.4} />}
      </svg>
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
  const [tab, setTab] = useState<'summary' | 'scorecard' | 'schedule'>('summary')

  const { paper, live, execution, duplicate_symbols: dupes } = overview
  const slip = execution.avg_slippage_bps

  const toggleFunding = (target: 'real' | 'virtual') => {
    if (!onChangeFunding) return
    onChangeFunding(fundingFilter === target ? 'all' : target)
  }

  const filteredScorecard = filterByFunding(execution.items, fundingFilter)
  const splitScorecard = splitByFunding(filteredScorecard)
  const filteredUpcoming = filterByFunding(overview.upcoming, fundingFilter)
  const splitUpcoming = splitByFunding(filteredUpcoming)

  const liveBreakdown =
    live.live_bots != null || live.semi_bots != null
      ? `완전자동 ${live.live_bots ?? 0} · 반자동 ${live.semi_bots ?? 0}`
      : `반자동·실거래 ${live.bots}개`
  const livePending = live.pending_approvals ?? overview.pending_approvals_count
  const liveTripped = live.tripped ?? 0
  const paperTripped = paper.tripped ?? 0

  const renderScoreRow = (it: AutotradeOverview['execution']['items'][number]) => (
    <tr key={it.bot_id} className={it.mode === 'paper' ? 'funding-row-virtual' : 'funding-row-real'}>
      <td>
        <button
          type="button"
          className="link"
          title={`${it.name} 상세 보기`}
          onClick={() => onSelectBot(it.bot_id)}
        >
          <b>{it.name}</b>
        </button>{' '}
        <span className={`cat-badge ${it.category}`}>{CAT_LABEL[it.category]}</span>
      </td>
      <td>
        <span className={`mode-badge ${it.mode}`}>{MODE_SHORT_LABEL[it.mode]}</span>
      </td>
      <td className={cls(it.paper_return_pct)}>
        {fmtPct(it.paper_return_pct)}{' '}
        <span className="muted small">
          ({it.paper_trades}회{it.paper_win_rate_pct != null ? ` · 승률 ${it.paper_win_rate_pct}%` : ''})
        </span>
      </td>
      <td className={cls(it.live_return_pct)}>
        {fmtPct(it.live_return_pct)}{' '}
        <span className="muted small">
          ({it.live_trades}회{it.live_win_rate_pct != null ? ` · 승률 ${it.live_win_rate_pct}%` : ''})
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

  const renderScheduleRow = (u: AutotradeOverview['upcoming'][number]) => (
    <tr key={u.bot_id} className={u.mode === 'paper' ? 'funding-row-virtual' : 'funding-row-real'}>
      <td>
        <button
          type="button"
          className="link"
          title={`${u.name} 상세 보기`}
          onClick={() => onSelectBot(u.bot_id)}
        >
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
        <h3 style={{ margin: 0, fontSize: 15 }}>📊 통합 관제 · 실제 vs 가상 자금 분리 현황</h3>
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
              title="실제 금액과 가상 금액을 분리해 합산 수익률 추이와 중복 종목을 확인합니다"
              onClick={() => setTab('summary')}
            >
              통합 요약
            </button>
            <button
              type="button"
              className={tab === 'scorecard' ? 'active' : ''}
              title="봇별 모의 수익률 대비 실거래 수익률 격차와 실제 체결 슬리피지(bps) 성적표를 확인합니다"
              onClick={() => setTab('scorecard')}
            >
              체결 성적표 ({execution.total_fills}건)
            </button>
            <button
              type="button"
              className={tab === 'schedule' ? 'active' : ''}
              title="실제·가상 봇별 다음 자동 실행 예정 시각과 최근 실행일을 확인합니다"
              onClick={() => setTab('schedule')}
            >
              실행 스케줄
            </button>
          </div>
        )}
        <button
          type="button"
          className="small"
          title={open ? '통합 관제 패널을 접어 개별 봇 화면을 넓게 봅니다' : '실제/가상 분리 자산 현황과 체결 성적표 패널을 펼칩니다'}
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
            title="실제 금액과 가상 금액을 분리해 합산 수익률 추이와 중복 종목을 확인합니다"
            onClick={() => setTab('summary')}
          >
            통합 요약
          </button>
          <button
            type="button"
            className={tab === 'scorecard' ? 'active' : ''}
            title="봇별 모의 수익률 대비 실거래 수익률 격차와 실제 체결 슬리피지(bps) 성적표를 확인합니다"
            onClick={() => setTab('scorecard')}
          >
            체결 성적표 ({execution.total_fills}건)
          </button>
          <button
            type="button"
            className={tab === 'schedule' ? 'active' : ''}
            title="실제·가상 봇별 다음 자동 실행 예정 시각과 최근 실행일을 확인합니다"
            onClick={() => setTab('schedule')}
          >
            실행 스케줄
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
                    title={fundingFilter === 'real' ? '다시 전체(실제+가상) 봇을 함께 봅니다' : '아래 목록과 표에서 실제 금액 봇만 골라 봅니다'}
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
                    title={fundingFilter === 'virtual' ? '다시 전체(실제+가상) 봇을 함께 봅니다' : '아래 목록과 표에서 가상 금액(모의) 봇만 골라 봅니다'}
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

          {tab === 'summary' && <CombinedReturnChart points={overview.combined_equity} fundingFilter={fundingFilter} />}

          {tab === 'scorecard' && (
            <div className="trades-wrap" style={{ marginTop: 8 }}>
              <table className="trades left-first">
                <thead>
                  <tr>
                    <th>봇 이름</th>
                    <th>자금 구분</th>
                    <th>가상(모의) 수익률</th>
                    <th>실제 수익률</th>
                    <th>실제-가상 격차</th>
                    <th>평균 체결 슬리피지</th>
                  </tr>
                </thead>
                <tbody>
                  {fundingFilter === 'all' ? (
                    <>
                      {splitScorecard.real.length > 0 && (
                        <>
                          <tr className="funding-table-group real">
                            <td colSpan={6}>💰 실제 금액 봇 (실거래 · 반자동 · {splitScorecard.real.length}개)</td>
                          </tr>
                          {splitScorecard.real.map(renderScoreRow)}
                        </>
                      )}
                      {splitScorecard.virtual.length > 0 && (
                        <>
                          <tr className="funding-table-group virtual">
                            <td colSpan={6}>🧪 가상 금액 봇 (모의투자 · {splitScorecard.virtual.length}개)</td>
                          </tr>
                          {splitScorecard.virtual.map(renderScoreRow)}
                        </>
                      )}
                    </>
                  ) : (
                    filteredScorecard.map(renderScoreRow)
                  )}
                  {filteredScorecard.length === 0 && (
                    <tr>
                      <td colSpan={6} className="muted">
                        {fundingFilter === 'real' ? '실제 금액(실거래·반자동) 봇이 없습니다.' : '가상 금액(모의투자) 봇이 없습니다.'}
                      </td>
                    </tr>
                  )}
                </tbody>
              </table>
            </div>
          )}

          {tab === 'schedule' && (
            <div className="trades-wrap" style={{ marginTop: 8 }}>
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
                  {fundingFilter === 'all' ? (
                    <>
                      {splitUpcoming.real.length > 0 && (
                        <>
                          <tr className="funding-table-group real">
                            <td colSpan={5}>💰 실제 금액 봇 (실거래 · 반자동 · {splitUpcoming.real.length}개)</td>
                          </tr>
                          {splitUpcoming.real.map(renderScheduleRow)}
                        </>
                      )}
                      {splitUpcoming.virtual.length > 0 && (
                        <>
                          <tr className="funding-table-group virtual">
                            <td colSpan={5}>🧪 가상 금액 봇 (모의투자 · {splitUpcoming.virtual.length}개)</td>
                          </tr>
                          {splitUpcoming.virtual.map(renderScheduleRow)}
                        </>
                      )}
                    </>
                  ) : (
                    filteredUpcoming.map(renderScheduleRow)
                  )}
                  {filteredUpcoming.length === 0 && (
                    <tr>
                      <td colSpan={5} className="muted">
                        {fundingFilter === 'real' ? '실제 금액(실거래·반자동) 봇이 없습니다.' : '가상 금액(모의투자) 봇이 없습니다.'}
                      </td>
                    </tr>
                  )}
                </tbody>
              </table>
            </div>
          )}
        </>
      )}
    </section>
  )
}
