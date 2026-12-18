import { useCallback, useEffect, useState } from 'react'
import { Link } from 'react-router-dom'
import { autotradeApi, PREFILL_KEY, type AutotradeOverview, type Bot, type BotCategory, type BotEvent, type BotFunding, type BotInput, type BotLedgerSnapshot, type BotMode, type Evaluation, type ExtractMode, type ExtractorMeta } from '../api/autotrade'
import { ApiError } from '../api/client'
import { marketApi, type MarketRegime } from '../api/market'
import { quantApi, type PortfolioModelMeta, type StrategyMeta, type TearSheet } from '../api/quant'
import { priceFormatter } from '../components/chart/format'
import CommitteePanel from '../components/ai/CommitteePanel'
import BotForm from '../components/autotrade/BotForm'
import { ApprovalDetails, approvalTime, approvalWarning } from '../components/autotrade/ApprovalDetails'
import OverviewPanel from '../components/autotrade/OverviewPanel'
import EntryTiming, { supportsEntryTiming } from '../components/autotrade/EntryTiming'
import { FeatureGuideBox, StrategyGuideBox } from '../components/GuideBox'
import TearSheetPanel from '../components/quant/TearSheetPanel'
import UnlockBar from '../components/trading/UnlockBar'
import { investingUrl } from '../lib/externalLinks'
import { FEATURE_GUIDES } from '../lib/featureGuides'
import {
  filterByFunding,
  isRealMode,
  MODE_DETAIL_LABEL,
  MODE_SHORT_LABEL,
  splitByFunding,
  summarizeFundingCapital,
  type FundingFilter,
} from '../lib/botFunding'
import { formatMultiStockLabel, getMultiBotStocks } from '../lib/multiDaytrade'

const CAT_LABEL: Record<BotCategory, string> = { swing: '스윙', daytrade: '단타', scalp: '스캘핑', rebalance: '리밸런싱', rotation: '순환매', dca: '적립식', webhook: '웹훅' }
const MODE_LABEL: Record<BotMode, string> = { paper: '모의', semi: '승인 후 주문', live: '실거래' }
const REBAL_LABEL: Record<string, string> = { daily: '매일', weekly: '매주', biweekly: '격주(2주)', monthly: '매월 초', quarterly: '분기 초', yearly: '매년 초', drift: '비중 편차 이탈' }
const EXTRACT_MODE_LABEL: Record<ExtractMode, string> = {
  daily: '📅 매일 새로 추출',
  once: '📌 처음 추출 종목 유지',
  intraday: '🔄 장중 실시간 재추출',
}

const money = (b: Bot, v: number | null | undefined) =>
  v == null ? '-' : `${priceFormatter(b.market)(v)}${b.market === 'KR' ? '원' : ' USD'}`
const pct = (v: number | null | undefined) => (v == null ? '-' : `${v > 0 ? '+' : ''}${v.toFixed(2)}%`)
const cls = (v: number | null | undefined) => (!v ? '' : v > 0 ? 'up' : 'down')
const symLabel = (bot: Bot, sym: string, nameHint?: string | null) => {
  const up = sym.trim().toUpperCase()
  const raw = nameHint?.trim() || bot.symbol_names?.[up] || bot.symbol_names?.[sym]
  return raw && raw.toUpperCase() !== up ? `${raw} (${sym})` : sym
}

function botHasRun(b: Bot): boolean {
  const s = b.state
  return !!(
    s.last_run_date ||
    s.equity.length ||
    s.trades.length ||
    (s.rebalances?.length ?? 0) > 0 ||
    s.position.qty > 0 ||
    Object.values(s.positions ?? {}).some((p) => p.qty > 0)
  )
}

function botPnl(b: Bot): number | null {
  const s = b.state
  if (b.capital <= 0) return null
  if (b.mode === 'paper') return s.equity_now != null ? (s.equity_now / b.capital - 1) * 100 : null
  if (s.equity_now != null && botHasRun(b)) return (s.equity_now / b.capital - 1) * 100
  const last = s.equity[s.equity.length - 1]
  return last ? (last.value / b.capital - 1) * 100 : null
}

/** Equity over trading days for a specific ledger (real vs virtual). Hover shows the value and return%. */
function Sparkline({
  points,
  bot,
  funding,
}: {
  points: { date: string; value: number }[]
  bot: Bot
  funding: BotFunding
}) {
  const [hover, setHover] = useState<number | null>(null)
  const real = funding === 'real'
  const stroke = real ? '#f0883e' : '#4fc3f7'
  if (points.length < 2) {
    return (
      <div className={`funding-chart-card ${funding}`}>
        <div className="funding-chart-head">
          <b className={real ? 'funding-text-real' : 'funding-text-virtual'}>
            {real ? '💰 실제 투자 자산 차트' : '🧪 가상 투자 자산 차트'}
          </b>
          {points.length === 1 && (
            <span className="small">
              {points[0].date} · <b>{money(bot, points[0].value)}</b>
            </span>
          )}
        </div>
        <p className="muted small funding-chart-empty">
          {real
            ? '실제 계좌 실행 기록이 2일 이상 쌓이면 실제 자산 추이 차트가 표시됩니다.'
            : '가상(모의) 실행 기록이 2일 이상 쌓이면 가상 자산 추이 차트가 표시됩니다.'}
        </p>
      </div>
    )
  }
  const W = 600, H = 124, P = 8
  const vals = points.map((p) => p.value)
  const lo = Math.min(...vals, bot.capital), hi = Math.max(...vals, bot.capital)
  const x = (i: number) => P + (i / (points.length - 1)) * (W - 2 * P)
  const y = (v: number) => (hi === lo ? H / 2 : H - P - ((v - lo) / (hi - lo)) * (H - 2 * P))
  const d = points.map((p, i) => `${i ? 'L' : 'M'}${x(i).toFixed(1)},${y(p.value).toFixed(1)}`).join('')
  const h = Math.max(0, Math.min(points.length - 1, hover ?? points.length - 1))
  const curVal = points[h].value
  const curRet = bot.capital > 0 ? (curVal / bot.capital - 1) * 100 : null
  return (
    <div className={`funding-chart-card ${funding}`}>
      <div className="funding-chart-head">
        <b className={real ? 'funding-text-real' : 'funding-text-virtual'}>
          {real ? '💰 실제 투자 자산 차트' : '🧪 가상 투자 자산 차트'}
        </b>
        <span className="small">
          <span className="muted">{points[h].date}</span>{' '}
          <b className="plain">{money(bot, curVal)}</b>{' '}
          <span className={cls(curRet)}>({pct(curRet)})</span>
        </span>
      </div>
      <div className="svg-chart">
        <svg className="spark" viewBox={`0 0 ${W} ${H}`} preserveAspectRatio="none" role="img" aria-label={real ? '봇 실제 자산 추이' : '봇 가상 자산 추이'}
             onMouseMove={(e) => {
               const r = (e.currentTarget as SVGSVGElement).getBoundingClientRect()
               const idx = Math.round((((e.clientX - r.left) / r.width) * W - P) / ((W - 2 * P) / (points.length - 1)))
               setHover(Math.max(0, Math.min(points.length - 1, idx)))
             }}
             onMouseLeave={() => setHover(null)}>
          <line x1={P} x2={W - P} y1={y(bot.capital)} y2={y(bot.capital)} className="axis-zero" strokeDasharray="3 3" />
          <path d={d} fill="none" stroke={stroke} strokeWidth={real ? 2.4 : 2.1} strokeDasharray={real ? undefined : '5 3'} />
          <line x1={x(h)} x2={x(h)} y1={P} y2={H - P} className="crosshair" />
          <circle cx={x(h)} cy={y(curVal)} r={4} fill={stroke} stroke="#111418" strokeWidth={2} />
        </svg>
      </div>
    </div>
  )
}

function LedgerRecordsSheet({
  bot,
  ledger,
  funding,
  isRebal,
}: {
  bot: Bot
  ledger: BotLedgerSnapshot
  funding: BotFunding
  isRebal: boolean
}) {
  const real = funding === 'real'
  const showSymbolCol = bot.kind === 'multi_daytrade' || bot.kind === 'scalp'
  return (
    <div className={`funding-sheet-card ${funding}`}>
      <div className="funding-sheet-head">
        <div>
          <b className={real ? 'funding-text-real' : 'funding-text-virtual'}>
            {real
              ? (isRebal ? '💰 실제 투자 리밸런싱 시트' : '💰 실제 투자 매매 시트')
              : (isRebal ? '🧪 가상 투자 리밸런싱 시트' : '🧪 가상 투자 매매 시트')}
          </b>{' '}
          <span className="muted small">
            {ledger.has_history
              ? `평가 ${money(bot, ledger.equity_now)} (${pct(ledger.return_pct)}) · 투입 ${money(bot, ledger.invested_now)}`
              : '기록 없음'}
          </span>
        </div>
        <span className="small muted">
          {isRebal ? `${ledger.rebalances.length}회` : `${ledger.trades.length}건`}
        </span>
      </div>
      {isRebal ? (
        <div className="trades-wrap">
          <table className="trades left-first">
            <thead><tr><th>날짜</th><th>사유</th><th>목표 비중</th><th>주문</th></tr></thead>
            <tbody>
              {[...ledger.rebalances].reverse().map((r, i) => (
                <tr key={i} className={real ? 'funding-row-real' : 'funding-row-virtual'}>
                  <td>{r.date}</td>
                  <td className="small">{r.reason}</td>
                  <td className="small muted">{Object.entries(r.weights).filter(([, w]) => w > 0).map(([k, w]) => `${k} ${w.toFixed(0)}%`).join(' · ')}</td>
                  <td>{r.trades}건</td>
                </tr>
              ))}
              {!ledger.rebalances.length && (
                <tr><td colSpan={4} className="muted">{real ? '아직 실제 투자 리밸런싱 기록이 없습니다.' : '아직 가상(모의) 리밸런싱 기록이 없습니다.'}</td></tr>
              )}
            </tbody>
          </table>
        </div>
      ) : (
        <div className="trades-wrap">
          <table className="trades">
            <thead>
              <tr>
                {showSymbolCol && <th>종목</th>}
                <th>진입</th><th>진입가</th><th>수량</th><th>청산</th><th>청산가</th><th>손익</th><th>수익률</th><th>사유</th>
              </tr>
            </thead>
            <tbody>
              {[...ledger.trades].reverse().map((t, i) => (
                <tr key={i} className={real ? 'funding-row-real' : 'funding-row-virtual'}>
                  {showSymbolCol && <td style={{ textAlign: 'left' }}><b>{t.symbol ? symLabel(bot, t.symbol) : '-'}</b></td>}
                  <td>{t.entry_date}</td>
                  <td>{money(bot, t.entry_price)}</td>
                  <td>{t.qty.toLocaleString()}</td>
                  <td>{t.exit_date ?? <span className="muted">보유 중</span>}</td>
                  <td>{t.exit_price != null ? money(bot, t.exit_price) : '-'}</td>
                  <td className={cls(t.pnl)}>{t.pnl != null ? money(bot, t.pnl) : '-'}</td>
                  <td className={cls(t.return_pct)}>{pct(t.return_pct)}</td>
                  <td className="muted small">{t.entry_reason}{t.exit_reason && ` → ${t.exit_reason}`}</td>
                </tr>
              ))}
              {!ledger.trades.length && (
                <tr>
                  <td colSpan={showSymbolCol ? 9 : 8} className="muted">
                    {real ? '아직 실제 투자 매매 기록이 없습니다.' : '아직 가상(모의) 매매 기록이 없습니다.'}
                  </td>
                </tr>
              )}
            </tbody>
          </table>
        </div>
      )}
    </div>
  )
}

function BotDetail({ bot, strategies, portfolioModels, extractors, onChanged, onDeleted }: {
  bot: Bot; strategies: StrategyMeta[]; portfolioModels: PortfolioModelMeta[]; extractors: ExtractorMeta[]; onChanged: (b: Bot) => void; onDeleted: () => void
}) {
  const [events, setEvents] = useState<BotEvent[]>([])
  const [evaluation, setEvaluation] = useState<Evaluation | null>(null)
  const [otp, setOtp] = useState('')
  const [targetMode, setTargetMode] = useState<BotMode>('semi')
  const [approveOtp, setApproveOtp] = useState('')
  const [showStockCheck, setShowStockCheck] = useState(false)
  const [whSecret, setWhSecret] = useState('')
  const [whCopied, setWhCopied] = useState('')
  const [confirmLive, setConfirmLive] = useState(false)
  const [editing, setEditing] = useState(false)
  const [busy, setBusy] = useState('')
  const [error, setError] = useState('')
  const [ledgerTab, setLedgerTab] = useState<'real' | 'virtual' | 'split'>(() => (isRealMode(bot.mode) ? 'real' : 'virtual'))
  const [logFilter, setLogFilter] = useState<FundingFilter>('all')
  const [botTearsheet, setBotTearsheet] = useState<{ funding: 'real' | 'virtual'; points: number; tearsheet: TearSheet } | null>(null)
  const isRebal = bot.kind === 'rebalance' || bot.kind === 'rotation'
  const isRot = bot.kind === 'rotation'
  const isScalp = bot.kind === 'scalp'
  const isMultiDt = bot.kind === 'multi_daytrade'
  const isDca = bot.kind === 'dca'
  const isWebhook = bot.kind === 'webhook'
  const meta = !isRebal && !isDca && !isWebhook && !isScalp ? strategies.find((s) => s.id === bot.strategy) : undefined
  const pModel = bot.kind === 'rebalance' ? portfolioModels.find((m) => m.id === bot.model) : undefined
  const extMeta = isMultiDt || (isScalp && bot.source === 'extractor') ? extractors.find((e) => e.id === bot.extractor) : undefined

  const loadEvents = useCallback(() => {
    autotradeApi.bot(bot.id).then((r) => setEvents(r.events)).catch(() => undefined)
  }, [bot.id])
  useEffect(() => {
    setEvaluation(null)
    setError('')
    setConfirmLive(false)
    setShowStockCheck(false)
    setWhSecret('')
    setWhCopied('')
    setLedgerTab(isRealMode(bot.mode) ? 'real' : 'virtual')
    setLogFilter('all')
    loadEvents()
  }, [bot.id, bot.mode, loadEvents])

  useEffect(() => {
    const f: 'real' | 'virtual' = ledgerTab === 'split' ? (isRealMode(bot.mode) ? 'real' : 'virtual') : ledgerTab
    let alive = true
    autotradeApi
      .tearsheet(bot.id, f)
      .then((res) => {
        if (alive) setBotTearsheet({ funding: res.funding, points: res.points, tearsheet: res.tearsheet })
      })
      .catch(() => {
        if (alive) setBotTearsheet(null)
      })
    return () => {
      alive = false
    }
  }, [bot.id, bot.mode, bot.updated_at, ledgerTab])

  const proposal = bot.state.pending_approval
  useEffect(() => {
    setApproveOtp('')
    setShowStockCheck(false)
  }, [bot.id, proposal?.id])

  const act = async (label: string, fn: () => Promise<{ bot?: Bot } | void>) => {
    setBusy(label)
    setError('')
    try {
      const r = await fn()
      if (r && 'bot' in r && r.bot) onChanged(r.bot)
      loadEvents()
    } catch (e) {
      setError((e as Error).message)
    } finally {
      setBusy('')
      setOtp('')
    }
  }

  const s = bot.state
  const pos = s.position
  const unreal = !isRebal && !isScalp && !isMultiDt && pos.qty && s.last_price ? (s.last_price / pos.entry_price - 1) * 100 : null
  const positions = s.positions ?? {}
  const heldSymbols = Object.values(positions).filter((p) => p.qty > 0).length
  const totalRebalVal = isRebal || isScalp || isMultiDt
    ? (bot.mode === 'paper' ? (s.equity_now ?? bot.capital) : Math.max(bot.capital, s.last_price ?? 0))
    : 0
  const scheduleNote = isMultiDt
    ? (bot.strategy === 'closing_bet'
      ? `상위 ${bot.scan_limit ?? 6}종목 추출 → 장 마감 25분 전 최대 ${bot.max_positions ?? 2}종목 종가베팅 · 익일 시초가 청산`
      : bot.timeframe !== '1d'
        ? `장중 상위 ${bot.scan_limit ?? 6}종목 ${bot.timeframe} 멀티 스캔 · 최대 ${bot.max_positions ?? 2}종목 동시 운용 · 마감 10분 전 당일 청산`
        : `장중 상위 ${bot.scan_limit ?? 6}종목 돌파/갭 감시 · 최대 ${bot.max_positions ?? 2}종목 진입 · 익일 시초가 청산`)
    : isScalp
      ? `장중 30초마다 조건·체결강도 감시${bot.entry_window_mins ? ` (개장 ${bot.entry_window_mins}분 집중 진입)` : ''} · 마감 10분 전 당일 청산`
      : bot.strategy === 'closing_bet'
        ? '장 마감 25분 전 종가베팅 진입 · 다음 날 시초가 청산'
        : isRebal
          ? `리밸런싱: ${REBAL_LABEL[bot.rebalance ?? 'monthly'] ?? bot.rebalance}${bot.rebalance === 'drift' ? ` (±${bot.drift_pct}%)` : ''} · 정규장 시작 1분 뒤`
          : bot.timeframe !== '1d'
            ? `장중 ${bot.timeframe} 봉 마감마다 실행 · 장 마감 10분 전 당일 강제 청산`
            : '매일 정규장 시작 1분 뒤 전날 종가 기준으로 판단·실행'

  const real = isRealMode(bot.mode)
  const eqNow = s.equity_now ?? (s.equity.length ? s.equity[s.equity.length - 1].value : bot.capital)
  const pnlPct = botPnl(bot)

  return (
    <section className={`bot-detail ${real ? 'detail-real' : 'detail-virtual'}`}>
      <div className="account-head">
        <h3>{bot.name}</h3>
        <span className={`cat-badge ${bot.category}`}>{CAT_LABEL[bot.category]}{bot.timeframe !== '1d' ? ` · ${bot.timeframe}` : ''}</span>
        {isMultiDt && <span className="multi-badge" title="여러 종목 리스트 또는 자동 추출 로직에서 후보군을 동시에 스캔하는 멀티 종목 단타 봇입니다">멀티</span>}
        <span className={`mode-badge ${bot.mode}`}>{MODE_SHORT_LABEL[bot.mode]}</span>
        <span className={`state-badge ${bot.enabled ? 'on' : ''}`}>{bot.enabled ? '켜짐' : '꺼짐'}</span>
        {s.pending_approval && <span className="match-badge" title="1클릭 승인을 기다리는 주문이 있습니다">✋ 승인 대기 ({s.pending_approval.orders.length}건)</span>}
        {s.tripped && <span className="warn-badge" title={s.tripped.reason}>🛑 보호 잠금</span>}
        {!s.tripped && s.cooldown_until && <span className="warn-badge" title={`${s.cooldown_until}까지 손절 후 휴식`}>⏳ 쿨다운 ~{s.cooldown_until}</span>}
        {!isRebal && !isScalp && !isMultiDt && (
          <a className="ext-link" href={investingUrl(bot.market, bot.symbol)} target="_blank" rel="noopener noreferrer" title="Investing.com에서 종목 정보·뉴스 보기">Investing ↗</a>
        )}
        <div className="spacer" />
        <button
          onClick={() => act('toggle', () => (bot.enabled ? autotradeApi.disable(bot.id) : autotradeApi.enable(bot.id)))}
          disabled={!!busy}
          title={
            bot.enabled
              ? '이 봇의 스케줄 자동 실행을 멈춥니다 (이미 보유 중인 주식은 그대로 유지)'
              : bot.mode === 'live'
                ? '주의: 켜면 정해진 스케줄마다 내 증권사 계좌로 실제 자동 주문이 나갑니다'
                : bot.mode === 'semi'
                  ? '켜면 정해진 시각마다 매매 신호를 점검하고 1클릭 승인 주문서를 준비합니다 (승인 시 실제 계좌 주문)'
                  : '정해진 시각마다 가상 자금으로 모의 자동매매를 실행하도록 켭니다'
          }
          className={bot.enabled ? '' : bot.mode === 'live' ? 'danger' : 'primary'}
        >
          {bot.enabled ? '끄기' : bot.mode === 'live' ? '켜기 (실제 주문)' : bot.mode === 'semi' ? '켜기 (반자동)' : '켜기 (모의)'}
        </button>
      </div>
      <div className={`funding-banner ${bot.mode === 'live' ? 'real-live' : bot.mode === 'semi' ? 'real-semi' : 'virtual'}`}>
        <div className="funding-banner-main">
          <b>
            {bot.mode === 'live'
              ? '💰 실제 금액 · 실거래 (완전자동)'
              : bot.mode === 'semi'
                ? '💰 실제 금액 · 승인 후 주문 (반자동)'
                : '🧪 가상 금액 · 모의투자 (실제 주문 없음)'}
          </b>
          <span className="small">
            {bot.mode === 'live'
              ? `배정 한도 ${money(bot, bot.capital)} 안에서 내 실제 증권사 계좌로 자동 주문이 실행됩니다.`
              : bot.mode === 'semi'
                ? `신호 발생 시 주문서를 준비하며, 내가 1클릭 승인할 때만 실제 계좌 자금(${money(bot, bot.capital)})으로 주문합니다.`
                : `연습용 가상 원금 ${money(bot, bot.capital)}으로만 계산합니다. 내 실제 증권사 계좌 잔고에는 전혀 영향이 없습니다.`}
          </span>
        </div>
        <span className="funding-banner-amt small">
          {real ? '실제 원금' : '가상 원금'} <b>{money(bot, bot.capital)}</b>
        </span>
      </div>
      <p className="muted small">
        {isMultiDt ? (
          <>
            <b>🔥 멀티 종목 단타 · {meta?.name ?? bot.strategy}</b>
            {bot.strategy === 'vol_breakout' && (
              bot.use_noise_k
                ? <> · <b>🎯 동적 노이즈 K (종목별 자동)</b></>
                : <> · 고정 K={bot.params?.k ?? 0.5}</>
            )}
            {' '}· 추출 로직: <b>{extMeta ? `${extMeta.badge} ${extMeta.name}` : bot.extractor ?? '거래량 폭발'}</b>
            {bot.extractor !== 'custom_list' && (
              <>
                {' '}· <b>{EXTRACT_MODE_LABEL[bot.extract_mode ?? (bot.strategy === 'vol_breakout' ? 'daily' : 'intraday')]}</b>
                {bot.extract_mode === 'once' && bot.locked_symbols?.length ? ` (${bot.locked_symbols.length}종목 고정)` : ''}
                {bot.extract_mode === 'daily' && bot.daily_locked_date ? ` (${bot.daily_locked_date} 추출)` : ''}
              </>
            )}
            {bot.extractor === 'custom_list' && bot.custom_symbols?.length ? ` (${bot.custom_symbols.join(', ')})` : ''}
            {bot.extractor === 'kiwoom_condition' ? ` (#${bot.condition_seq}${bot.condition_name ? ` ${bot.condition_name}` : ''})` : ''}
            {extMeta?.uses_universe && bot.universe
              ? bot.universe === 'custom' && bot.custom_symbols?.length
                ? ` · 🎯 직접 고른 후보군 (${bot.custom_symbols.length}종목: ${bot.custom_symbols.map((sym) => symLabel(bot, sym)).join(', ')})`
                : ` · 후보군 ${bot.universe}`
              : ''}
            {' '}· 상위 {bot.scan_limit ?? 6}종목 감시 · 최대 {bot.max_positions ?? 2}종목 동시 보유 (일 {bot.max_trades_per_day ?? 8}회)
            {bot.risk && (bot.risk.stop_loss_pct || bot.risk.take_profit_pct || bot.risk.trailing_stop_pct) ? (
              <>
                {' '}· 🛡️ 보호막(
                {[
                  bot.risk.stop_loss_pct ? `손절 -${bot.risk.stop_loss_pct}%` : '',
                  bot.risk.take_profit_pct ? `익절 +${bot.risk.take_profit_pct}%` : '',
                  bot.risk.trailing_stop_pct ? `트레일링 -${bot.risk.trailing_stop_pct}%` : '',
                ].filter(Boolean).join(' / ')}
                )
              </>
            ) : null}
            {' '}· 운용 자금 {money(bot, bot.capital)} · {scheduleNote}
          </>
        ) : isScalp ? (
          <>
            <b>
              ⚡ 스캘핑 (
              {bot.source === 'kiwoom_condition'
                ? `영웅문 조건식 #${bot.condition_seq}${bot.condition_name ? ` ${bot.condition_name}` : ''}`
                : bot.source === 'extractor'
                  ? `자동 추출: ${extMeta ? `${extMeta.badge} ${extMeta.name}` : bot.extractor ?? '거래량 폭발'}`
                  : `주도주 지정: ${(bot.custom_symbols ?? []).join(', ')}`}
              )
            </b>
            {' '}· 체결강도 ≥ {bot.min_strength ?? 120}% · 등락 +{bot.min_gain_pct ?? 1}%~+{bot.max_gain_pct ?? 22}%{bot.above_vwap ? ' · VWAP↑' : ''}
            {' '}· 익절 +{bot.take_profit_pct ?? 2}% / 칼손절 -{bot.stop_loss_pct ?? 1}%{bot.trailing_stop_pct ? ` / 트레일링 -${bot.trailing_stop_pct}%` : ''}
            {' '}· 최대 {bot.max_positions ?? 1}종목 (일 {bot.max_trades_per_day ?? 5}회) · 운용 자금 {money(bot, bot.capital)} · {scheduleNote}
          </>
        ) : isRot ? (
          <>
            <b>종목발굴 순환매 ({bot.preset})</b> · 후보군 {bot.universe} · 상위 {bot.top_n}종목 (유지버퍼 {bot.hold_buffer}위) · 운용 자금 {money(bot, bot.capital)} · {scheduleNote}
          </>
        ) : isWebhook ? (
          <>
            {symLabel(bot, bot.symbol)} · <b>외부 신호 웹훅 봇 (TradingView 연동)</b> · 토큰 {bot.webhook_secret_hint ?? '설정됨'} · 운용 자금 {money(bot, bot.capital)} · 외부 웹훅 신호 수신 즉시 실행
          </>
        ) : isDca ? (
          <>
            {symLabel(bot, bot.symbol)} · <b>스마트 적립식 모으기</b> ({REBAL_LABEL[bot.rebalance ?? 'weekly']} · 기본 {money(bot, bot.base_amount)}
            {bot.smart_scale ? ` · 세일 ${bot.dip_mult}x / 과열 ${bot.peak_mult}x` : ''}) · 총 한도 {money(bot, bot.capital)}
          </>
        ) : isRebal ? (
          <>
            <b>{pModel?.name ?? bot.model}</b> ({pModel?.theory}){bot.buy_only ? ' · 💰 무매도 추가입금 전용' : ''} · 운용 자금 {money(bot, bot.capital)} · {scheduleNote}
          </>
        ) : (
          <>
            {symLabel(bot, bot.symbol)} · <b>{bot.custom_strategy_name ? `🧩 ${bot.custom_strategy_name}` : (meta?.name ?? bot.strategy)}</b>{meta?.theory ? ` (${meta.theory})` : bot.custom_strategy_name ? ' (노코드 커스텀 전략)' : ''} ·{' '}
            {Object.entries(bot.params).map(([k, v]) => `${k}=${v}`).join(', ')}
            {bot.risk && (bot.risk.stop_loss_pct || bot.risk.take_profit_pct || bot.risk.trailing_stop_pct) ? (
              <>
                {' '}· 🛡️ 보호막(
                {[
                  bot.risk.stop_loss_pct ? `손절 -${bot.risk.stop_loss_pct}%` : '',
                  bot.risk.take_profit_pct ? `익절 +${bot.risk.take_profit_pct}%` : '',
                  bot.risk.trailing_stop_pct ? `트레일링 -${bot.risk.trailing_stop_pct}%` : '',
                ].filter(Boolean).join(' / ')}
                )
              </>
            ) : null}
            {' '}· 운용 자금 {money(bot, bot.capital)} · {scheduleNote}
          </>
        )}
      </p>
      {isMultiDt && (() => {
        const picked = getMultiBotStocks(bot, evaluation?.candidates)
        const effExtMode: ExtractMode = bot.extract_mode ?? (bot.strategy === 'vol_breakout' ? 'daily' : 'intraday')
        const canRefresh = bot.extractor !== 'custom_list' && (effExtMode === 'once' || effExtMode === 'daily')
        return (
          <div className="selected-stocks-box">
            <div className="selected-stocks-head">
              <div>
                <b>{picked.label} ({picked.items.length}종목)</b>
                <span className="muted small"> · {picked.hint}</span>
              </div>
              {canRefresh ? (
                <button
                  type="button"
                  className="small"
                  disabled={!!busy}
                  title="최신 기준으로 후보 종목을 다시 추출해 교체합니다 (이미 보유 중인 종목은 유지)"
                  onClick={() => act('refresh', async () => {
                    const r = await autotradeApi.refreshCandidates(bot.id)
                    setEvaluation(r.evaluation)
                    return { bot: r.bot }
                  })}
                >
                  {busy === 'refresh' ? '재추출 중…' : '🔄 다시 추출'}
                </button>
              ) : (
                <button
                  type="button"
                  className="small"
                  disabled={!!busy}
                  title="현재 감시 종목의 최신 시세와 신호를 지금 점검합니다"
                  onClick={() => act('eval', async () => {
                    const ev = await autotradeApi.evaluate(bot.id)
                    setEvaluation(ev)
                    return ev.bot ? { bot: ev.bot } : undefined
                  })}
                >
                  {busy === 'eval' ? '점검 중…' : '🔍 종목·신호 갱신'}
                </button>
              )}
            </div>
            {picked.items.length > 0 ? (
              <div className="locked-chips">
                {picked.items.map((it) => (
                  <span key={it.symbol} className={`locked-chip ${it.held ? 'held' : ''}`}>
                    {formatMultiStockLabel(it)}
                    {it.held && <span className="match-badge" style={{ marginLeft: 4 }}>보유</span>}
                  </span>
                ))}
              </div>
            ) : (
              <p className="muted small" style={{ margin: 0 }}>
                아직 선택된 종목이 없습니다. 오른쪽 <b>[{canRefresh ? '🔄 다시 추출' : '🔍 종목·신호 갱신'}]</b> 버튼을 누르면 선택 종목이 바로 표시됩니다.
              </p>
            )}
          </div>
        )
      })()}
      <StrategyGuideBox
        theory={isRebal ? pModel?.theory : meta?.theory}
        guide={isRebal ? pModel?.guide : meta?.guide}
      />
      {isWebhook && (
        <div className="panel" style={{ marginBottom: 12 }}>
          <div className="account-head">
            <h4>🔗 외부 웹훅(TradingView) 연동 설정</h4>
            <span className="muted small">수신 시 봇이 <b>켜짐</b> 상태여야 동작하며, 현재 운용 모드({MODE_LABEL[bot.mode]}) 규칙을 그대로 따릅니다.</span>
          </div>
          <p className="small" style={{ wordBreak: 'break-all', margin: '6px 0' }}>
            <b>웹훅 수신 URL:</b> <code>{`${window.location.origin}/api/autotrade/webhook/${bot.id}`}</code>{' '}
            <button
              type="button"
              className="small"
              title="트레이딩뷰 알림창의 Webhook URL 칸에 붙여넣을 주소를 복사합니다"
              onClick={() => {
                navigator.clipboard?.writeText(`${window.location.origin}/api/autotrade/webhook/${bot.id}`)
                setWhCopied('url')
              }}
            >
              {whCopied === 'url' ? '복사됨 ✓' : 'URL 복사'}
            </button>
          </p>
          <div className="bot-actions" style={{ marginBottom: 8 }}>
            <button
              type="button"
              disabled={!!busy}
              title="암호화 저장된 비밀 토큰을 확인해 아래 JSON 템플릿에 자동으로 채워 넣습니다"
              onClick={() => act('wh_show', async () => {
                const r = await autotradeApi.webhookSecret(bot.id, false)
                setWhSecret(r.secret)
                return r
              })}
            >
              🔑 비밀 토큰 확인
            </button>
            <button
              type="button"
              disabled={!!busy}
              title="기존 비밀 토큰을 즉시 폐기하고 새 보안 토큰으로 교체합니다 (유출 의심 시 사용)"
              onClick={() => confirm('비밀 토큰을 새로 발급하면 기존 트레이딩뷰 알림의 토큰도 바꿔야 합니다. 재발급할까요?') && act('wh_rot', async () => {
                const r = await autotradeApi.webhookSecret(bot.id, true)
                setWhSecret(r.secret)
                return r
              })}
            >
              🔄 새 토큰 재발급
            </button>
            {bot.mode === 'paper' && bot.enabled && (
              <>
                <button
                  type="button"
                  disabled={!!busy}
                  title="모의 모드에서 실제 웹훅 매수 신호가 들어왔을 때 정상 체결되는지 지금 바로 테스트합니다"
                  onClick={() => act('wh_test_buy', async () => {
                    const sec = whSecret || (await autotradeApi.webhookSecret(bot.id, false)).secret
                    setWhSecret(sec)
                    await autotradeApi.sendTestWebhook(bot.id, sec, 'buy')
                    return await autotradeApi.bot(bot.id)
                  })}
                >
                  🧪 모의 매수 신호 테스트
                </button>
                <button
                  type="button"
                  disabled={!!busy}
                  title="모의 모드에서 웹훅 전량 청산(exit) 신호가 들어왔을 때 정상 매도되는지 테스트합니다"
                  onClick={() => act('wh_test_exit', async () => {
                    const sec = whSecret || (await autotradeApi.webhookSecret(bot.id, false)).secret
                    setWhSecret(sec)
                    await autotradeApi.sendTestWebhook(bot.id, sec, 'exit')
                    return await autotradeApi.bot(bot.id)
                  })}
                >
                  🧪 모의 청산 신호 테스트
                </button>
              </>
            )}
          </div>
          {(() => {
            const tpl = JSON.stringify({
              secret: whSecret || '<비밀 토큰 확인 클릭>',
              symbol: bot.symbol,
              action: '{{strategy.order.action}}',
              price: '{{close}}',
              qty_pct: 100,
              bar_time: '{{timenow}}',
              reason: 'TradingView 알림 신호',
            }, null, 2)
            return (
              <div>
                <div className="small muted" style={{ marginBottom: 4 }}>
                  트레이딩뷰(TradingView) Alert Message 예시 (<code>action</code>: <code>buy</code> / <code>sell</code> / <code>exit</code>):{' '}
                  <button
                    type="button"
                    className="small"
                    title="트레이딩뷰 알림 메시지 칸에 그대로 붙여넣을 JSON 본문을 복사합니다"
                    onClick={() => {
                      navigator.clipboard?.writeText(tpl)
                      setWhCopied('json')
                    }}
                  >
                    {whCopied === 'json' ? 'JSON 복사됨 ✓' : 'JSON 복사'}
                  </button>
                </div>
                <pre className="small" style={{ background: '#0d1117', padding: 8, borderRadius: 6, overflowX: 'auto', margin: 0 }}>{tpl}</pre>
              </div>
            )
          })()}
        </div>
      )}
      {proposal && (
        <div className="panel" style={{ borderColor: '#388bfd', marginBottom: 12 }}>
          <div className="account-head">
            <h4>✋ 1클릭 승인 대기 주문 ({proposal.date})</h4>
            <span className="muted small">승인 만료 {approvalTime(proposal.expires_at)} (한국 시간)</span>
            <div className="spacer" />
            <UnlockBar />
          </div>
          {proposal.reason && <p className="small muted">{proposal.reason}</p>}
          <ul>
            {proposal.orders.map((o, idx) => (
              <li key={idx} className={o.side === 'BUY' ? 'up' : 'down'}>
                <b>{o.symbol}</b> {o.side === 'BUY' ? '매수' : '매도'} {o.qty.toLocaleString()}주 ({o.kind === 'limit' && o.level ? `지정가 ${money(bot, o.level)}` : o.kind === 'stop' && o.level ? `조건가 ${money(bot, o.level)}` : '시장가'}) — {o.text}
                <ApprovalDetails order={o} market={bot.market} />
              </li>
            ))}
          </ul>
          <div className="modal-actions" style={{ justifyContent: 'flex-start' }}>
            <input
              className="otp-input"
              inputMode="numeric"
              maxLength={6}
              placeholder="OTP(잠금시)"
              value={approveOtp}
              title="위 거래 잠금이 이미 풀려 있으면 비워두어도 되며, 잠겨 있으면 여기에 OTP 6자리를 입력해 바로 승인할 수 있습니다"
              onChange={(e) => setApproveOtp(e.target.value.replace(/\D/g, ''))}
            />
            <button
              className="primary"
              disabled={!!busy}
              title={proposal.intraday_step ? '유효 시간과 가격 조건을 다시 확인하고 통과한 주문을 전송합니다. 시장가 체결 가격은 달라질 수 있습니다.' : '준비된 주문 수량과 가격을 확인하고 토스증권으로 주문을 전송합니다'}
              onClick={() => act('approve', async () => {
                const code = approveOtp || undefined
                setApproveOtp('')
                const r = await autotradeApi.approve(bot.id, proposal.id, code)
                setError(approvalWarning(r.result.sent, proposal.orders.length))
                return r
              })}
            >
              {busy === 'approve' ? '전송 중…' : '✓ 1클릭 승인 주문 전송'}
            </button>
            <button
              disabled={!!busy}
              title="화면에 표시된 주문 제안을 건너뜁니다"
              onClick={() => act('skip', () => autotradeApi.skip(bot.id, proposal.id))}
            >
              이번 주문 건너뛰기
            </button>
            {proposal.orders.length > 0 && (
              <button
                type="button"
                className={showStockCheck ? 'active' : ''}
                title="승인 대기 중인 첫 종목의 주가 흐름과 위험을 무료로 점검합니다. 이 버튼으로 주문이 전송되지는 않습니다."
                onClick={() => setShowStockCheck((v) => !v)}
              >
                {showStockCheck ? '종목 점검 닫기' : '주문 전 무료 점검'}
              </button>
            )}
          </div>
          {showStockCheck && proposal.orders[0] && (
            <div style={{ marginTop: 10, paddingTop: 10, borderTop: '1px solid var(--border)' }}>
              <CommitteePanel
                market={bot.market}
                symbol={proposal.orders[0].symbol}
                orderContext={{
                  side: proposal.orders[0].side,
                  qty: proposal.orders[0].qty,
                  price: proposal.orders[0].level ?? proposal.orders[0].signal_price,
                  reason: proposal.orders[0].text,
                }}
                autoRun
              />
            </div>
          )}
        </div>
      )}
      {s.tripped && (
        <p className="warn">
          <b>🛑 서킷브레이커 자동 보호 작동 ({s.tripped.date}):</b> {s.tripped.reason}. 상태를 점검한 뒤 오른쪽 위 <b>켜기</b>를 누르면 잠금이 해제되고 새 기준점부터 감시를 재개합니다.
        </p>
      )}
      {error && <p className="error" role="alert">{error}</p>}

      <div className="stat-tiles">
        <div className="stat-tile">
          <span className="muted small">{real ? '💰 실제 보유' : '🧪 가상 보유'}</span>
          {isRebal ? (
            <>
              <b>{heldSymbols ? `${heldSymbols}/${bot.assets?.length ?? bot.top_n ?? 0} 종목` : '미구성'}</b>
              <span className="small muted">최근 리밸런싱 {s.last_rebalance_date ?? '-'}</span>
            </>
          ) : isScalp || isMultiDt ? (
            <>
              <b>{heldSymbols ? `${heldSymbols}/${bot.max_positions ?? (isMultiDt ? 2 : 1)} 종목` : '관망 중'}</b>
              <span className="small muted">오늘 매매 {s.today_trades_count ?? 0}/{bot.max_trades_per_day ?? (isMultiDt ? 8 : 5)}회</span>
            </>
          ) : (
            <>
              <b>{pos.qty ? `${pos.qty.toLocaleString()}주` : '없음'}</b>
              {pos.qty > 0 && <span className="small">평균 {money(bot, pos.entry_price)} · <span className={cls(unreal)}>{pct(unreal)}</span></span>}
            </>
          )}
        </div>
        <div className={`stat-tile ${real ? 'tile-real' : 'tile-virtual'}`}>
          <span className="muted small">{real ? '💰 실제 평가자산 (자금 대비)' : '🧪 가상 평가자산 (모의)'}</span>
          <b className={cls(pnlPct)}>{pct(pnlPct)}</b>
          <span className="small">
            {money(bot, eqNow)}
            {bot.mode === 'paper'
              ? ` · 현금 ${money(bot, s.cash)}`
              : s.invested_now
                ? ` · 투입 ${money(bot, s.invested_now)}`
                : ` · 원금 ${money(bot, bot.capital)}`}
          </span>
        </div>
        <div className="stat-tile">
          <span className="muted small">마지막 실행</span>
          <b>{s.last_run_date ?? '-'}</b>
          <span className="small muted">대기 주문 {s.pending.length}건</span>
        </div>
        <div className="stat-tile">
          <span className="muted small">{isRebal ? '리밸런싱' : isDca ? '적립 평단가 비교' : '매매'}</span>
          {isRebal ? (
            <>
              <b>{(s.rebalances ?? []).length}회</b>
              <span className="small muted">{REBAL_LABEL[bot.rebalance ?? 'monthly']}</span>
            </>
          ) : isDca ? (
            <>
              <b>{s.dca_stats?.steps ?? 0}회 적립</b>
              <span className="small muted">
                {s.dca_stats?.saved_pct != null
                  ? `일반 적립 대비 평단 ${s.dca_stats.saved_pct >= 0 ? `-${s.dca_stats.saved_pct.toFixed(2)}% 절감` : `+${Math.abs(s.dca_stats.saved_pct).toFixed(2)}%`}`
                  : `누적 투입 ${money(bot, s.dca_stats?.total_invested ?? 0)}`}
              </span>
            </>
          ) : (
            <>
              <b>{s.trades.filter((t) => t.exit_date).length}회</b>
              <span className="small muted">승 {s.trades.filter((t) => (t.pnl ?? 0) > 0).length}</span>
            </>
          )}
        </div>
      </div>

      <div className="bot-actions">
        <button
          disabled={!!busy}
          title="실제 주문은 절대 보내지 않고, 최신 시세 기준으로 매수·매도·리밸런싱 신호가 떴는지만 안전하게 확인합니다"
          onClick={() => act('eval', async () => {
            const ev = await autotradeApi.evaluate(bot.id)
            setEvaluation(ev)
            return ev.bot ? { bot: ev.bot } : undefined
          })}
        >
          {busy === 'eval' ? '점검 중…' : '지금 점검 (주문 없음)'}
        </button>
        {bot.mode === 'paper' && !isWebhook && (
          <>
            <button
              disabled={!!busy}
              title="정해진 스케줄 시각을 기다리지 않고 지금 바로 가상 자금 모의 실행을 1회 수행합니다"
              onClick={() => act('run', () => autotradeApi.run(bot.id))}
            >
              {busy === 'run' ? '실행 중…' : '오늘 실행 (모의)'}
            </button>
            <button
              disabled={!!busy}
              title="이 봇의 가상 보유 수량과 모의 수익 기록을 모두 지우고 처음 원금 상태로 초기화합니다"
              onClick={() => confirm(supportsEntryTiming(bot) ? '모의 기록과 매수 시각 비교 기록을 모두 지울까요?' : '모의 기록을 모두 지울까요?') && act('reset', () => autotradeApi.reset(bot.id))}
            >
              모의 초기화
            </button>
          </>
        )}
        <button disabled={!!busy} title="이 봇의 운용 자금·전략 파라미터·리밸런싱 설정을 수정합니다" onClick={() => setEditing(true)}>설정 변경</button>
        <button
          className="link danger-link"
          disabled={!!busy}
          title="이 봇과 실행 로그를 삭제합니다 (토스증권 실제 계좌의 보유 주식에는 영향을 주지 않습니다)"
          onClick={() => confirm('봇을 삭제할까요?') && act('del', async () => { await autotradeApi.remove(bot.id); onDeleted() })}
        >
          삭제
        </button>
      </div>

      {supportsEntryTiming(bot) && (
        <EntryTiming key={`${bot.id}-${bot.strategy}`} bot={bot} />
      )}

      {evaluation && (
        <div className="panel">
          <h4>점검 결과 · {evaluation.date} 실행 예정 ({evaluation.bar_date} 기준)</h4>
          {isRebal && (
            <p className="small">
              {evaluation.due ? <><b>리밸런싱 예정:</b> {evaluation.reason}</> : <span className="muted">오늘은 리밸런싱 조건에 해당하지 않습니다.</span>}
            </p>
          )}
          {evaluation.orders.length ? (
            <ul>{evaluation.orders.map((o, i) => <li key={i} className={o.side === 'buy' ? 'up' : 'down'}>{o.text}</li>)}</ul>
          ) : <p className="muted">신호 없음 — 다음 실행 때 주문하지 않습니다.</p>}
          {!isRebal && !isScalp && !isMultiDt && (
            <p className="muted small">현재 보유 {evaluation.position.qty}주 · 최근가 {money(bot, evaluation.last)}{evaluation.today_open ? ` · 오늘 시가 ${money(bot, evaluation.today_open)}` : ''}</p>
          )}
        </div>
      )}

      {(isScalp || isMultiDt) && Object.keys(positions).length > 0 && (
        <>
          <h4>{isMultiDt ? '🔥 멀티 단타 보유 포지션' : '⚡ 스캘핑 보유 포지션'} ({Object.keys(positions).length}종목)</h4>
          <div className="trades-wrap">
            <table className="trades left-first">
              <thead>
                <tr><th>종목</th><th>보유</th><th>진입가</th><th>고점(트레일링)</th><th>현재가</th><th>평가손익률</th></tr>
              </thead>
              <tbody>
                {Object.entries(positions).map(([sym, p]) => {
                  const px = s.last_prices?.[sym] ?? p.entry_price
                  const ret = p.entry_price > 0 ? (px / p.entry_price - 1) * 100 : 0
                  return (
                    <tr key={sym}>
                      <td><b>{symLabel(bot, sym, p.name)}</b></td>
                      <td>{p.qty.toLocaleString()}주</td>
                      <td>{money(bot, p.entry_price)}</td>
                      <td>{money(bot, p.peak_price ?? p.entry_price)}</td>
                      <td>{money(bot, px)}</td>
                      <td className={cls(ret)}><b>{pct(ret)}</b></td>
                    </tr>
                  )
                })}
              </tbody>
            </table>
          </div>
        </>
      )}

      {isMultiDt && (() => {
        const cands = evaluation?.candidates ?? s.last_candidates ?? []
        const isVolBreakout = bot.strategy === 'vol_breakout'
        const effExtMode: ExtractMode = bot.extract_mode ?? (isVolBreakout ? 'daily' : 'intraday')
        const showRefreshBtn = bot.extractor !== 'custom_list' && (effExtMode === 'once' || effExtMode === 'daily')
        return (
          <>
            {botTearsheet && botTearsheet.points >= 2 && (
              <TearSheetPanel
                tearsheet={botTearsheet.tearsheet}
                title={`${bot.name} (${botTearsheet.funding === 'real' ? '실제 투자' : '가상 모의'})`}
                subtitle={`${bot.market} · 기록 ${botTearsheet.points}일`}
                compact
              />
            )}

            <div className="account-head" style={{ marginTop: 4 }}>
              <h4 style={{ margin: 0 }}>
                {isVolBreakout
                  ? `⚡ 변동성 돌파 실시간 감시 (${cands.length}종목)`
                  : `🔍 추출 후보 & 전략 신호 스캔 (${cands.length}종목)`}
              </h4>
              {s.last_extract_at && (
                <span className="muted small">
                  최근 추출: {new Date(s.last_extract_at).toLocaleTimeString('ko-KR', { hour: '2-digit', minute: '2-digit', hour12: false })}
                </span>
              )}
              <div className="spacer" />
              {showRefreshBtn && (
                <button
                  type="button"
                  className="small"
                  disabled={!!busy}
                  title={
                    effExtMode === 'once'
                      ? '고정해 둔 후보 종목을 지금 최신 기준으로 새로 추출해 교체합니다 (이미 보유 중인 종목은 유지)'
                      : '오늘 추출된 후보 종목을 지금 최신 기준으로 다시 추출해 갱신합니다 (주문 없음)'
                  }
                  onClick={() => act('refresh', async () => {
                    const r = await autotradeApi.refreshCandidates(bot.id)
                    setEvaluation(r.evaluation)
                    return { bot: r.bot }
                  })}
                >
                  {busy === 'refresh' ? '재추출 중…' : '🔄 후보 종목 다시 추출'}
                </button>
              )}
              <button
                type="button"
                className="small"
                disabled={!!busy}
                title="현재 설정된 후보 종목의 최신 시세와 전략 진입 신호를 즉시 점검합니다 (주문 없음)"
                onClick={() => act('eval', async () => {
                  const ev = await autotradeApi.evaluate(bot.id)
                  setEvaluation(ev)
                  return ev.bot ? { bot: ev.bot } : undefined
                })}
              >
                {busy === 'eval' ? '점검 중…' : '🔍 지금 신호 점검'}
              </button>
            </div>
            {cands.length > 0 ? (
              <div className="trades-wrap">
                {isVolBreakout ? (
                  <table className="trades left-first">
                    <thead>
                      <tr>
                        <th>종목</th>
                        <th>오늘 시가</th>
                        <th>현재가</th>
                        <th>목표 돌파가 (K)</th>
                        <th>돌파 거리</th>
                        <th>추출 근거</th>
                        <th>전략 판정</th>
                      </tr>
                    </thead>
                    <tbody>
                      {cands.map((c) => (
                        <tr key={c.symbol}>
                          <td>
                            <b>{c.name !== c.symbol ? `${c.name} (${c.symbol})` : c.symbol}</b>
                            {c.held && <span className="match-badge">보유 중</span>}
                          </td>
                          <td className="muted">{c.today_open != null && c.today_open > 0 ? money(bot, c.today_open) : '-'}</td>
                          <td>
                            <div>{c.price > 0 ? money(bot, c.price) : '-'}</div>
                            <span className={`small ${cls(c.change_pct)}`}>{pct(c.change_pct)}</span>
                          </td>
                          <td>
                            {c.trigger_price != null && c.trigger_price > 0 ? (
                              <>
                                <b>{money(bot, c.trigger_price)}</b>
                                <div className="small muted">
                                  {bot.use_noise_k ? '동적 ' : ''}K={(c.applied_k ?? bot.params?.k ?? 0.5).toFixed(2)}
                                </div>
                              </>
                            ) : '-'}
                          </td>
                          <td className="small">
                            {c.distance_pct != null ? (
                              c.distance_pct <= 0 ? (
                                <span className="up"><b>🔥 돌파 (+{Math.abs(c.distance_pct).toFixed(2)}%)</b></span>
                              ) : (
                                <span className={c.distance_pct <= 0.8 ? 'up' : 'muted'}>
                                  +{c.distance_pct.toFixed(2)}% 남음
                                </span>
                              )
                            ) : '-'}
                          </td>
                          <td className="small">
                            <b>{c.score.toFixed(0)}점</b>{' '}
                            {c.tags && c.tags.length > 0 ? (
                              <span className="reason-tags" style={{ display: 'inline-flex', verticalAlign: 'middle' }}>
                                {c.tags.map((tg, idx) => <span key={idx} className="reason-tag">{tg}</span>)}
                              </span>
                            ) : c.noise_ratio != null ? (
                              <span className="reason-tag">노이즈 {c.noise_ratio.toFixed(2)}</span>
                            ) : (
                              <span className="muted">{c.extract_reason ?? '-'}</span>
                            )}
                          </td>
                          <td className="small">
                            {c.signal === 'buy'
                              ? <span className="up"><b>✓ 돌파 매수</b> — {c.signal_reason}</span>
                              : c.signal === 'sell'
                                ? <span className="down"><b>↘ 매도 신호</b> — {c.signal_reason}</span>
                                : <span className="muted">{c.signal_reason ?? c.reject_reason ?? '대기 중'}</span>}
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                ) : (
                  <table className="trades left-first">
                    <thead>
                      <tr><th>종목</th><th>현재가</th><th>등락률</th><th>점수 · 추출 근거</th><th>전략 판정</th></tr>
                    </thead>
                    <tbody>
                      {cands.map((c) => (
                        <tr key={c.symbol}>
                          <td>
                            <b>{c.name !== c.symbol ? `${c.name} (${c.symbol})` : c.symbol}</b>
                            {c.held && <span className="match-badge">보유 중</span>}
                          </td>
                          <td>{c.price > 0 ? money(bot, c.price) : '-'}</td>
                          <td className={cls(c.change_pct)}>{pct(c.change_pct)}</td>
                          <td className="small">
                            <b>{c.score.toFixed(0)}점</b>{' '}
                            {c.tags && c.tags.length > 0 ? (
                              <span className="reason-tags" style={{ display: 'inline-flex', verticalAlign: 'middle' }}>
                                {c.tags.map((tg, idx) => <span key={idx} className="reason-tag">{tg}</span>)}
                              </span>
                            ) : (
                              <span className="muted">{c.extract_reason ?? '-'}</span>
                            )}
                          </td>
                          <td className="small">
                            {c.signal === 'buy'
                              ? <span className="up"><b>✓ 매수 신호</b> — {c.signal_reason}</span>
                              : c.signal === 'sell'
                                ? <span className="down"><b>↘ 매도 신호</b> — {c.signal_reason}</span>
                                : <span className="muted">{c.signal_reason ?? c.reject_reason ?? '대기 중'}</span>}
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                )}
              </div>
            ) : (
              <p className="muted small">
                {isVolBreakout
                  ? '위 [🔍 지금 추출·신호 점검] 버튼을 누르면 저노이즈 후보 종목의 오늘 시가·목표 돌파가(K)·돌파까지 남은 거리를 한눈에 확인할 수 있습니다.'
                  : '위 [🔍 지금 추출·신호 점검] 버튼을 누르면 설정한 추출 로직으로 후보 종목을 뽑아 각 종목의 전략 신호를 한눈에 확인할 수 있습니다.'}
              </p>
            )}
          </>
        )
      })()}

      {isScalp && (() => {
        const cands = evaluation?.candidates ?? s.last_candidates ?? []
        if (!cands.length) return null
        return (
          <>
            <h4>🔍 스캘핑 후보 스캔 · 실시간 체결강도 ({cands.length}종목)</h4>
            <div className="trades-wrap">
              <table className="trades left-first">
                <thead>
                  <tr><th>종목</th><th>현재가</th><th>등락률</th><th>체결강도</th><th>VWAP</th><th>스프레드</th><th>판정</th></tr>
                </thead>
                <tbody>
                  {cands.map((c) => (
                    <tr key={c.symbol}>
                      <td><b>{c.name !== c.symbol ? `${c.name} (${c.symbol})` : c.symbol}</b></td>
                      <td>{money(bot, c.price)}</td>
                      <td className={cls(c.change_pct)}>{pct(c.change_pct)}</td>
                      <td className={(c.strength ?? 0) >= (bot.min_strength ?? 120) ? 'up' : 'muted'}><b>{c.strength == null ? '—' : c.strength.toFixed(0) + '%'}</b></td>
                      <td className="small">{c.vwap != null ? `${money(bot, c.vwap)} (${c.above_vwap ? '위' : '아래'})` : '-'}</td>
                      <td className="small muted">{c.spread_pct != null ? `${c.spread_pct.toFixed(2)}%` : '-'}</td>
                      <td className="small">{c.qualified ? <span className="up"><b>✓ 진입 조건 충족</b></span> : <span className="muted">{c.reject_reason ?? '보류'}</span>}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </>
        )
      })()}

          {isRot && Object.keys(positions).length > 0 && !bot.assets && (
            <>
              <h4>순환매 현재 보유 종목 ({Object.keys(positions).length}종목)</h4>
              <div className="trades-wrap">
                <table className="trades left-first">
                  <thead>
                    <tr><th>종목</th><th>보유</th><th>평균단가</th><th>현재가</th><th>현재 비중</th><th>목표 비중</th></tr>
                  </thead>
                  <tbody>
                    {Object.entries(positions).map(([sym, p]) => {
                      const px = s.last_prices?.[sym] ?? p.entry_price
                      const curW = totalRebalVal > 0 && px ? (p.qty * px / totalRebalVal) * 100 : 0
                      const tgtW = s.target_weights?.[sym]
                      return (
                        <tr key={sym}>
                          <td><b>{symLabel(bot, sym, p.name)}</b></td>
                          <td>{p.qty.toLocaleString()}주</td>
                          <td>{money(bot, p.entry_price)}</td>
                          <td>{px ? money(bot, px) : '-'}</td>
                          <td>{curW.toFixed(1)}%</td>
                          <td><b>{tgtW != null ? `${tgtW.toFixed(1)}%` : '교체 대기'}</b></td>
                        </tr>
                      )
                    })}
                  </tbody>
                </table>
              </div>
            </>
          )}

      {isRebal && bot.assets && (
        <>
          <h4>포트폴리오 보유 · 목표 비중</h4>
          <div className="trades-wrap">
            <table className="trades left-first">
              <thead>
                <tr><th>종목</th><th>역할</th><th>보유</th><th>평균단가</th><th>현재가</th><th>현재 비중</th><th>목표 비중</th></tr>
              </thead>
              <tbody>
                {bot.assets.map((a) => {
                  const p = positions[a.symbol]
                  const qty = p?.qty ?? 0
                  const px = s.last_prices?.[a.symbol] ?? p?.entry_price
                  const curW = totalRebalVal > 0 && px ? (qty * px / totalRebalVal) * 100 : 0
                  const tgtW = s.target_weights?.[a.symbol] ?? (pModel?.uses_weights ? a.weight : null)
                  return (
                    <tr key={a.symbol}>
                      <td>
                        <b>{a.symbol}</b> {a.name && a.name !== a.symbol && <span className="muted small">{a.name}</span>}{' '}
                        <a className="ext-link" href={investingUrl(bot.market, a.symbol)} target="_blank" rel="noopener noreferrer">↗</a>
                      </td>
                      <td className="small muted">{a.role === 'defensive' ? '방어' : '공격'}</td>
                      <td>{qty ? `${qty.toLocaleString()}주` : '-'}</td>
                      <td>{qty && p?.entry_price ? money(bot, p.entry_price) : '-'}</td>
                      <td>{px ? money(bot, px) : '-'}</td>
                      <td>{curW.toFixed(1)}%</td>
                      <td><b>{tgtW != null ? `${tgtW.toFixed(1)}%` : '-'}</b></td>
                    </tr>
                  )
                })}
              </tbody>
            </table>
          </div>
        </>
      )}

      <div className="panel live-panel">
        {bot.mode === 'paper' ? (
          <>
            <h4>운용 모드 전환 (반자동 · 실거래)</h4>
            <p className="small">
              처음 실전에 들어갈 때는 봇이 신호·수량만 계산해 알려주고 내가 버튼 한 번으로 승인하는 <b>승인 후 주문(반자동)</b> 모드를 추천합니다.
              <b>실거래(완전자동)</b> 모드에서 봇을 켜면 확인 없이 실제 주문이 바로 나갑니다. 전환 직후에는 안전을 위해 봇이 꺼진 상태가 됩니다.
            </p>
            <div className="tabs" style={{ marginBottom: 8 }}>
              <button
                type="button"
                className={targetMode === 'semi' ? 'active' : ''}
                title="봇이 주문서를 미리 준비해 알림을 보내면 내가 1클릭 승인했을 때만 실제 주문이 나갑니다"
                onClick={() => setTargetMode('semi')}
              >
                ✋ 승인 후 주문 (반자동 · 권장)
              </button>
              <button
                type="button"
                className={targetMode === 'live' ? 'active' : ''}
                title="신호가 발생하면 사람 확인 없이 정해진 시각에 자동으로 실제 주문을 보냅니다"
                onClick={() => setTargetMode('live')}
              >
                ⚡ 실거래 (완전자동)
              </button>
            </div>
            <label className="check small" title="모의 테스트를 충분히 마쳤으며 실제 토스증권 계좌와 연결된다는 점을 확인합니다">
              <input type="checkbox" checked={confirmLive} onChange={(e) => setConfirmLive(e.target.checked)} />
              {targetMode === 'semi' ? '승인 클릭 시 실제 돈으로 주문이 나간다는 것을 이해했습니다' : '실제 돈으로 무인 자동 주문된다는 것을 이해했습니다'}
            </label>
            <div className="modal-actions" style={{ justifyContent: 'flex-start' }}>
              <input
                className="otp-input"
                inputMode="numeric"
                maxLength={6}
                placeholder="OTP"
                value={otp}
                title="모드 전환 보안을 위해 스마트폰 인증 앱의 6자리 OTP 숫자를 입력하세요"
                onChange={(e) => setOtp(e.target.value.replace(/\D/g, ''))}
              />
              <button
                className={targetMode === 'live' ? 'danger' : 'primary'}
                disabled={!confirmLive || otp.length !== 6 || !!busy}
                title="확인 체크와 OTP 6자리를 입력하면 선택한 실전 모드로 전환합니다"
                onClick={() => act('mode', () => autotradeApi.mode(bot.id, targetMode, otp))}
              >
                {targetMode === 'semi' ? '반자동(승인 후 주문) 전환' : '실거래 모드로 전환'}
              </button>
            </div>
          </>
        ) : (
          <div className="modal-actions" style={{ justifyContent: 'flex-start', flexWrap: 'wrap' }}>
            <span className="small">현재 <b>{MODE_LABEL[bot.mode]}</b> 모드입니다. 이미 들어간 주문·보유는 모의로 바꿔도 그대로 남습니다.</span>
            {bot.mode === 'live' && (
              <button disabled={!!busy} title="무인 자동 주문을 멈추고 신호 발생 시 내가 1클릭 승인할 때만 주문하는 반자동 모드로 바꿉니다" onClick={() => act('mode', () => autotradeApi.mode(bot.id, 'semi'))}>
                반자동(승인 후 주문)으로 전환
              </button>
            )}
            <button disabled={!!busy} title="실제 계좌 주문을 멈추고 안전한 가상 모의투자 모드로 되돌립니다" onClick={() => act('mode', () => autotradeApi.mode(bot.id, 'paper'))}>
              모의 모드로 전환
            </button>
          </div>
        )}
      </div>

      {(() => {
        const emptySnap = (funding: BotFunding): BotLedgerSnapshot => ({
          funding,
          has_history: false,
          last_run_date: null,
          equity_now: bot.capital,
          invested_now: 0,
          cash: bot.capital,
          pnl_now: 0,
          return_pct: null,
          held_count: 0,
          position: { qty: 0, entry_price: 0, entry_date: null },
          positions: {},
          last_price: null,
          last_prices: {},
          equity: [],
          trades: [],
          rebalances: [],
        })
        const activeSnap = (funding: BotFunding): BotLedgerSnapshot => ({
          funding,
          has_history: botHasRun(bot),
          last_run_date: s.last_run_date,
          equity_now: eqNow,
          invested_now: s.invested_now ?? 0,
          cash: s.cash ?? Math.max(0, eqNow - (s.invested_now ?? 0)),
          pnl_now: s.pnl_now ?? (eqNow - bot.capital),
          return_pct: pnlPct,
          held_count: heldSymbols || (pos.qty > 0 ? 1 : 0),
          position: pos,
          positions: s.positions,
          last_price: s.last_price,
          last_prices: s.last_prices,
          equity: s.equity,
          trades: s.trades,
          rebalances: s.rebalances ?? [],
        })
        const realLedger = bot.ledgers?.real ?? (real ? activeSnap('real') : emptySnap('real'))
        const virtualLedger = bot.ledgers?.virtual ?? (!real ? activeSnap('virtual') : emptySnap('virtual'))
        const realCount = isRebal ? realLedger.rebalances.length : realLedger.trades.length
        const virtualCount = isRebal ? virtualLedger.rebalances.length : virtualLedger.trades.length
        const filteredEvents = filterByFunding(events, logFilter)
        return (
          <>
            <div className="funding-section-bar" style={{ marginTop: 4 }}>
              <span className="small">
                <b>📊 이 봇의 실제 · 가상 장부 차트 · 시트</b>{' '}
                <span className="muted">· 모드를 바꾸지 않아도 실제 기록과 가상 기록을 따로 확인할 수 있습니다</span>
              </span>
              <div className="tabs">
                <button
                  type="button"
                  className={ledgerTab === 'real' ? 'active small' : 'small'}
                  title="이 봇의 실제 계좌(실거래·반자동) 자산 차트와 매매 시트만 봅니다"
                  onClick={() => setLedgerTab('real')}
                >
                  💰 실제 ({realCount})
                </button>
                <button
                  type="button"
                  className={ledgerTab === 'virtual' ? 'active small' : 'small'}
                  title="이 봇의 가상(모의투자) 자산 차트와 매매 시트만 봅니다"
                  onClick={() => setLedgerTab('virtual')}
                >
                  🧪 가상 ({virtualCount})
                </button>
                <button
                  type="button"
                  className={ledgerTab === 'split' ? 'active small' : 'small'}
                  title="실제 투자와 가상 투자의 차트와 시트를 나란히 분리해서 비교합니다"
                  onClick={() => setLedgerTab('split')}
                >
                  ⚖️ 따로 비교
                </button>
              </div>
            </div>

            {ledgerTab === 'split' ? (
              <>
                <div className="funding-charts-grid">
                  <Sparkline points={realLedger.equity} bot={bot} funding="real" />
                  <Sparkline points={virtualLedger.equity} bot={bot} funding="virtual" />
                </div>
                <div className="funding-sheets-stack">
                  <LedgerRecordsSheet bot={bot} ledger={realLedger} funding="real" isRebal={isRebal} />
                  <LedgerRecordsSheet bot={bot} ledger={virtualLedger} funding="virtual" isRebal={isRebal} />
                </div>
              </>
            ) : ledgerTab === 'real' ? (
              <>
                <Sparkline points={realLedger.equity} bot={bot} funding="real" />
                <LedgerRecordsSheet bot={bot} ledger={realLedger} funding="real" isRebal={isRebal} />
              </>
            ) : (
              <>
                <Sparkline points={virtualLedger.equity} bot={bot} funding="virtual" />
                <LedgerRecordsSheet bot={bot} ledger={virtualLedger} funding="virtual" isRebal={isRebal} />
              </>
            )}

            {botTearsheet && botTearsheet.points >= 2 && (
              <TearSheetPanel
                tearsheet={botTearsheet.tearsheet}
                title={`${bot.name} (${botTearsheet.funding === 'real' ? '실제 투자' : '가상 모의'})`}
                subtitle={`${bot.market} · 기록 ${botTearsheet.points}일`}
                compact
              />
            )}

            <div className="account-head" style={{ marginTop: 4 }}>
              <h4 style={{ margin: 0 }}>실행 로그</h4>
              <div className="tabs">
                <button type="button" className={logFilter === 'all' ? 'active small' : 'small'} onClick={() => setLogFilter('all')}>
                  전체 ({events.length})
                </button>
                <button type="button" className={logFilter === 'real' ? 'active small' : 'small'} onClick={() => setLogFilter('real')}>
                  💰 실제 ({events.filter((e) => isRealMode(e.mode)).length})
                </button>
                <button type="button" className={logFilter === 'virtual' ? 'active small' : 'small'} onClick={() => setLogFilter('virtual')}>
                  🧪 가상 ({events.filter((e) => !isRealMode(e.mode)).length})
                </button>
              </div>
            </div>
            <div className="bot-log">
              {filteredEvents.map((e) => (
                <div key={e.id} className={`log-row ${e.level}`}>
                  <span className="muted">{new Date(e.at).toLocaleString('ko-KR', { month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit', hour12: false })}</span>
                  <span className={`mode-badge ${e.mode}`}>{MODE_SHORT_LABEL[e.mode]}</span>
                  <span>{e.message}</span>
                </div>
              ))}
              {!filteredEvents.length && <p className="muted small">해당 구분의 기록이 없습니다.</p>}
            </div>
          </>
        )
      })()}

      {editing && (
        <BotForm strategies={strategies} portfolioModels={portfolioModels} bot={bot} initial={bot} onClose={() => setEditing(false)}
                 onSubmit={async (b) => onChanged((await autotradeApi.update(bot.id, b)).bot)} />
      )}
    </section>
  )
}

export default function AutoTradePage() {
  const [bots, setBots] = useState<Bot[]>([])
  const [fundingFilter, setFundingFilter] = useState<FundingFilter>('all')
  const [filter, setFilter] = useState<'all' | BotCategory>('all')
  const [selected, setSelected] = useState<string | null>(null)
  const [strategies, setStrategies] = useState<StrategyMeta[]>([])
  const [portfolioModels, setPortfolioModels] = useState<PortfolioModelMeta[]>([])
  const [extractors, setExtractors] = useState<ExtractorMeta[]>([])
  const [status, setStatus] = useState<{ halted: boolean; scheduler: { running: boolean; last_tick: string | null } } | null>(null)
  const [overview, setOverview] = useState<AutotradeOverview | null>(null)
  const [regimes, setRegimes] = useState<{ KR: MarketRegime; US: MarketRegime } | null>(null)
  const [creating, setCreating] = useState<(Partial<BotInput> & { category?: BotCategory }) | null>(null)
  const [resumeOtp, setResumeOtp] = useState('')
  const [error, setError] = useState<{ code: string; message: string } | null>(null)

  const load = useCallback(() => {
    autotradeApi.bots().then((r) => setBots(r.items)).catch((e) => setError({ code: e instanceof ApiError ? e.code : '', message: e.message }))
    autotradeApi.status().then(setStatus).catch(() => undefined)
    autotradeApi.overview().then(setOverview).catch(() => undefined)
    marketApi.regimes().then(setRegimes).catch(() => undefined)
  }, [])

  useEffect(() => {
    quantApi.strategies().then((r) => setStrategies(r.items)).catch(() => undefined)
    quantApi.portfolioModels().then((r) => setPortfolioModels(r.items)).catch(() => undefined)
    autotradeApi.extractors().then((r) => setExtractors(r.extractors)).catch(() => undefined)
    load()
    const prefill = sessionStorage.getItem(PREFILL_KEY) // from Quant Lab: single or portfolio
    if (prefill) {
      sessionStorage.removeItem(PREFILL_KEY)
      setCreating(JSON.parse(prefill))
    }
    const t = window.setInterval(() => document.visibilityState === 'visible' && load(), 30_000)
    return () => window.clearInterval(t)
  }, [load])

  const { real: realAll, virtual: virtualAll } = splitByFunding(bots)
  const realSummary = summarizeFundingCapital(realAll)
  const virtualSummary = summarizeFundingCapital(virtualAll)

  const fundingBots = filterByFunding(bots, fundingFilter)
  const visibleBots = filter === 'all' ? fundingBots : fundingBots.filter((b) => b.category === filter)
  const { real: realVisible, virtual: virtualVisible } = splitByFunding(visibleBots)
  const realVisSummary = summarizeFundingCapital(realVisible)
  const virtualVisSummary = summarizeFundingCapital(virtualVisible)
  const orderedVisible = [...realVisible, ...virtualVisible]

  useEffect(() => {
    if ((!selected || !orderedVisible.some((b) => b.id === selected)) && orderedVisible.length) {
      setSelected(orderedVisible[0].id)
    }
  }, [orderedVisible, selected])

  const upsert = (b: Bot) => {
    setBots((list) => (list.some((x) => x.id === b.id) ? list.map((x) => (x.id === b.id ? b : x)) : [...list, b]))
    autotradeApi.overview().then(setOverview).catch(() => undefined)
    window.dispatchEvent(new Event('mt:bots-changed'))
  }
  const current = orderedVisible.find((b) => b.id === selected) ?? bots.find((b) => b.id === selected)
  const countOf = (c: BotCategory) => fundingBots.filter((b) => b.category === c).length

  const renderBotCard = (b: Bot) => {
    const p = botPnl(b)
    const real = isRealMode(b.mode)
    const multiKind = b.kind === 'rebalance' || b.kind === 'rotation' || b.kind === 'scalp' || b.kind === 'multi_daytrade'
    const heldCount = multiKind
      ? Object.values(b.state.positions ?? {}).filter((x) => x.qty > 0).length
      : b.state.position.qty
    const heldLabel = multiKind
      ? (heldCount ? `${heldCount}종목 보유` : (b.kind === 'scalp' || b.kind === 'multi_daytrade' ? '관망 중' : '미구성'))
      : (heldCount ? `${heldCount}주 보유` : '미보유')
    const eqNow = b.state.equity_now
    const showEq = eqNow != null && (b.mode === 'paper' || botHasRun(b))
    const multiPicks = b.kind === 'multi_daytrade' ? getMultiBotStocks(b) : null
    return (
      <button
        key={b.id}
        className={`bot-item ${real ? `real-item mode-${b.mode}` : 'virtual-item'} ${b.id === selected ? 'active' : ''}`}
        title={
          multiPicks && multiPicks.items.length > 0
            ? `${b.name} · ${multiPicks.label} (${multiPicks.items.length}): ${multiPicks.items.map((x) => formatMultiStockLabel(x)).join(', ')}`
            : `${b.name} (${MODE_DETAIL_LABEL[b.mode]}) 상세 상태·수익률·실행 기록 보기`
        }
        onClick={() => setSelected(b.id)}
      >
        <div className="bot-item-top">
          <b className="bot-item-name">{b.name}</b>
          <span className={`cat-badge ${b.category}`}>{CAT_LABEL[b.category]}</span>
          {b.kind === 'multi_daytrade' && <span className="multi-badge">멀티</span>}
          <span className={`mode-badge ${b.mode}`}>{MODE_SHORT_LABEL[b.mode]}</span>
          {b.state.pending_approval && <span className="match-badge">✋</span>}
        </div>
        <div className="bot-item-sub small">
          <span className={`dot ${b.enabled ? 'on' : ''}`} /> {b.enabled ? '켜짐' : '꺼짐'} · {heldLabel}
          <span className={`spacer-r ${cls(p)}`}>{pct(p)}</span>
        </div>
        <div className="bot-item-money small">
          <span>{real ? '실제 원금' : '가상 원금'} {money(b, b.capital)}</span>
          {showEq && (
            <span className={`spacer-r ${cls(p)}`}>평가 {money(b, eqNow)}</span>
          )}
        </div>
        {multiPicks && multiPicks.items.length > 0 && (
          <div className="bot-item-picks">
            <span className="bot-pick-tag">{multiPicks.badge}</span>
            {multiPicks.items.slice(0, 3).map((it) => (
              <span key={it.symbol} className={`bot-pick-chip ${it.held ? 'held' : ''}`}>
                {formatMultiStockLabel(it, true)}
              </span>
            ))}
            {multiPicks.items.length > 3 && (
              <span className="bot-pick-more">+{multiPicks.items.length - 3}</span>
            )}
          </div>
        )}
      </button>
    )
  }

  return (
    <div className="autotrade">
      <div className="account-head autotrade-head">
        <h2>자동매매</h2>
        <Link className="positions-link" to="/positions" title="실제 계좌에서 보유한 주식의 가격, 수익률과 같은 종목을 보유한 봇을 확인합니다.">실거래 현황 →</Link>
        {status && (
          <span className="small muted">
            <i className={`dot ${status.scheduler.running && !status.halted ? 'on' : ''}`} /> 스케줄러 {status.scheduler.running ? '동작 중' : '정지'}
            {status.scheduler.last_tick && ` · ${new Date(status.scheduler.last_tick).toLocaleTimeString('ko-KR', { hour12: false })}`}
          </span>
        )}
        {regimes && (
          <span
            className="small muted"
            title={`마켓 타이밍 기준 — 국내(${regimes.KR.benchmark}): ${regimes.KR.close ?? '-'} / 미국(${regimes.US.benchmark}): ${regimes.US.close ?? '-'}`}
          >
            시장온도: 국내 <b>{regimes.KR.label}</b> · 미국 <b>{regimes.US.label}</b>
          </span>
        )}
        <div className="spacer" />
        {status?.halted ? (
          <>
            <span className="error small">전체 중지 상태 — 모든 봇이 멈춰 있습니다</span>
            <input
              className="otp-input"
              inputMode="numeric"
              maxLength={6}
              placeholder="OTP"
              value={resumeOtp}
              title="전체 중지를 해제하려면 스마트폰 인증 앱의 6자리 OTP 숫자를 입력하세요"
              onChange={(e) => setResumeOtp(e.target.value.replace(/\D/g, ''))}
            />
            <button
              disabled={resumeOtp.length !== 6}
              title="OTP 6자리를 확인해 비상 전체 중지 상태를 해제합니다"
              onClick={async () => {
                try { await autotradeApi.resume(resumeOtp); load() } catch (e) { alert((e as Error).message) } finally { setResumeOtp('') }
              }}
            >
              재개
            </button>
          </>
        ) : (
          <button
            className="danger"
            title="비상 정지 버튼: 즉시 모든 봇의 스케줄 실행을 멈추고 봇이 내놓은 미체결 주문을 모두 취소합니다"
            onClick={async () => {
              if (!confirm('모든 봇을 멈추고 봇이 낸 미체결 주문을 취소할까요?')) return
              const r = await autotradeApi.halt()
              alert(`전체 중지됨 · 취소한 주문 ${r.cancelled}건`)
              load()
            }}
          >
            ■ 전체 중지
          </button>
        )}
        <button
          className="primary"
          title="새로운 스윙·단타·스캘핑·리밸런싱·순환매·적립식·웹훅 자동매매 봇을 만듭니다 (처음엔 안전한 모의 모드·꺼진 상태로 생성)"
          onClick={() => setCreating({
            category: filter === 'all' ? 'swing' : filter,
            ...(filter === 'scalp'
              ? { kind: 'scalp' }
              : filter === 'rebalance'
                ? { kind: 'rebalance' }
                : filter === 'rotation'
                  ? { kind: 'rotation' }
                  : filter === 'dca'
                    ? { kind: 'dca' }
                    : filter === 'webhook'
                      ? { kind: 'webhook' }
                      : {}),
          })}
        >
          + 봇 만들기
        </button>
      </div>

      <div className="funding-filter-bar" role="tablist" aria-label="실제 금액 및 가상 금액 필터">
        <button
          type="button"
          role="tab"
          aria-selected={fundingFilter === 'all'}
          className={`fund-tab all${fundingFilter === 'all' ? ' active' : ''}`}
          title="실제 금액(실거래·반자동) 봇과 가상 금액(모의) 봇을 그룹으로 나누어 모두 봅니다"
          onClick={() => setFundingFilter('all')}
        >
          <span>전체 봇</span>
          <b className="fund-tab-cnt">{bots.length}</b>
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={fundingFilter === 'real'}
          className={`fund-tab real${fundingFilter === 'real' ? ' active' : ''}`}
          title="실제 내 증권사 계좌 자금으로 주문하는 실거래·반자동 봇만 모아 봅니다"
          onClick={() => setFundingFilter('real')}
        >
          <span>💰 실제 금액 (실거래·반자동)</span>
          <b className="fund-tab-cnt">{realAll.length}</b>
          {realAll.length > 0 && (
            <span className="fund-tab-meta">가동 {realSummary.enabled}{realSummary.text ? ` · ${realSummary.text}` : ''}</span>
          )}
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={fundingFilter === 'virtual'}
          className={`fund-tab virtual${fundingFilter === 'virtual' ? ' active' : ''}`}
          title="실제 주문 없이 가상 자금으로 연습·검증 중인 모의투자 봇만 모아 봅니다"
          onClick={() => setFundingFilter('virtual')}
        >
          <span>🧪 가상 금액 (모의투자)</span>
          <b className="fund-tab-cnt">{virtualAll.length}</b>
          {virtualAll.length > 0 && (
            <span className="fund-tab-meta">가동 {virtualSummary.enabled}{virtualSummary.text ? ` · ${virtualSummary.text}` : ''}</span>
          )}
        </button>
      </div>

      <div className="tabs bot-filter-tabs" style={{ marginBottom: 10 }}>
        <button className={filter === 'all' ? 'active' : ''} title="선택한 자금 구분에 해당하는 모든 전략 종류를 봅니다" onClick={() => setFilter('all')}>전체 {fundingBots.length}</button>
        <button className={filter === 'swing' ? 'active' : ''} title="일봉 기준으로 며칠~몇 주 추세를 타는 스윙봇만 모아서 봅니다" onClick={() => setFilter('swing')}>스윙봇 {countOf('swing')}</button>
        <button className={filter === 'daytrade' ? 'active' : ''} title="실전 분봉 눌림목·당일고가 돌파·양전·종가베팅 등 단타봇만 봅니다" onClick={() => setFilter('daytrade')}>단타봇 {countOf('daytrade')}</button>
        <button className={filter === 'scalp' ? 'active' : ''} title="영웅문 조건검색식과 실시간 체결강도로 초단타 매매하는 스캘핑 봇만 봅니다" onClick={() => setFilter('scalp')}>⚡ 스캘핑 봇 {countOf('scalp')}</button>
        <button className={filter === 'rebalance' ? 'active' : ''} title="여러 ETF를 묶어 정기적으로 목표 비중을 맞춰주는 자산배분 리밸런싱 봇만 봅니다" onClick={() => setFilter('rebalance')}>리밸런싱 봇 {countOf('rebalance')}</button>
        <button className={filter === 'rotation' ? 'active' : ''} title="종목 발굴 상위 N종목을 매주·매월 자동 교체해 굴리는 순환매 봇만 봅니다" onClick={() => setFilter('rotation')}>순환매 봇 {countOf('rotation')}</button>
        <button className={filter === 'dca' ? 'active' : ''} title="세일 구간에 더 사고 과열 구간에 덜 사며 꾸준히 모으는 스마트 적립식 봇만 봅니다" onClick={() => setFilter('dca')}>적립식 봇 {countOf('dca')}</button>
        <button className={filter === 'webhook' ? 'active' : ''} title="트레이딩뷰 등 외부 차트 웹훅 알림을 받아 자동 주문하는 웹훅 봇만 봅니다" onClick={() => setFilter('webhook')}>웹훅 봇 {countOf('webhook')}</button>
      </div>
      <FeatureGuideBox guide={FEATURE_GUIDES.autotrade} />
      {overview && bots.length > 0 && (
        <OverviewPanel
          overview={overview}
          fundingFilter={fundingFilter}
          onChangeFunding={setFundingFilter}
          onSelectBot={(id) => {
            const target = bots.find((b) => b.id === id)
            setFilter('all')
            if (target && fundingFilter !== 'all' && ((fundingFilter === 'real') !== isRealMode(target.mode))) {
              setFundingFilter('all')
            }
            setSelected(id)
          }}
        />
      )}

      {error?.code === 'toss_credentials_required' && <p className="placeholder">토스증권 API 키가 필요합니다. <Link to="/settings">설정에서 등록하기 →</Link></p>}

      <div className="autotrade-body">
        <aside className="bot-list">
          {!bots.length ? (
            <p className="muted small">
              아직 봇이 없습니다. <b>+ 봇 만들기</b>로 스윙·단타·리밸런싱 봇을 시작하거나, 퀀트 랩에서 바로 생성하세요.
            </p>
          ) : !orderedVisible.length ? (
            <p className="muted small">
              {fundingFilter === 'real'
                ? '조건에 맞는 실제 금액(실거래·반자동) 봇이 없습니다.'
                : fundingFilter === 'virtual'
                  ? '조건에 맞는 가상 금액(모의투자) 봇이 없습니다.'
                  : '이 카테고리에 만든 봇이 없습니다.'}
            </p>
          ) : (
            <>
              {fundingFilter !== 'virtual' && (
                <div className="bot-group real">
                  <div className="bot-group-head real">
                    <span>💰 실제 금액 봇 <b>({realVisible.length})</b></span>
                    {realVisSummary.text && <span className="bot-group-sum">{realVisSummary.text}</span>}
                  </div>
                  {realVisible.length > 0 ? (
                    <div className="bot-group-items">{realVisible.map(renderBotCard)}</div>
                  ) : (
                    <p className="bot-group-empty muted small">실제 계좌로 돌리는 봇 없음</p>
                  )}
                </div>
              )}
              {fundingFilter !== 'real' && (
                <div className="bot-group virtual">
                  <div className="bot-group-head virtual">
                    <span>🧪 가상 금액 봇 <b>({virtualVisible.length})</b></span>
                    {virtualVisSummary.text && <span className="bot-group-sum">{virtualVisSummary.text}</span>}
                  </div>
                  {virtualVisible.length > 0 ? (
                    <div className="bot-group-items">{virtualVisible.map(renderBotCard)}</div>
                  ) : (
                    <p className="bot-group-empty muted small">가상(모의) 봇 없음</p>
                  )}
                </div>
              )}
            </>
          )}
        </aside>
        {current ? (
          <BotDetail bot={current} strategies={strategies} portfolioModels={portfolioModels} extractors={extractors} onChanged={upsert}
                     onDeleted={() => { setBots((l) => l.filter((x) => x.id !== current.id)); setSelected(null); window.dispatchEvent(new Event('mt:bots-changed')) }} />
        ) : <div className="placeholder muted">봇을 선택하세요.</div>}
      </div>

      {creating && strategies.length > 0 && (
        <BotForm strategies={strategies} portfolioModels={portfolioModels} initial={creating} onClose={() => setCreating(null)}
                 onSubmit={async (b) => { const r = await autotradeApi.create(b); upsert(r.bot); setSelected(r.bot.id) }} />
      )}
    </div>
  )
}
