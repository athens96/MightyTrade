import { useMemo } from 'react'
import { useNavigate } from 'react-router-dom'
import { MOBILE, useMediaQuery } from '../../hooks/useMediaQuery'
import { PREFILL_KEY } from '../../api/autotrade'
import type { BacktestResult } from '../../api/quant'
import { priceFormatter } from '../chart/format'
import ChartDiagnosis from '../chart/ChartDiagnosis'
import TradingChart, { type ChartMarker } from '../chart/TradingChart'
import { DOWN, UP, sanitize } from '../../indicators/registry'
import { investingUrl } from '../../lib/externalLinks'
import EquityChart from './EquityChart'
import MetricsTable from './MetricsTable'
import RiskAuditCard from './RiskAuditCard'
import TearSheetPanel from './TearSheetPanel'
import TradesTable from './TradesTable'

export const day = (t: number | null) => (t ? new Date(t * 1000).toISOString().slice(0, 10) : '-')

export default function BacktestView({
  result,
  title,
  onCreateBot,
}: {
  result: BacktestResult
  title: string
  onCreateBot?: () => void
}) {
  const isMobile = useMediaQuery(MOBILE)
  const money = priceFormatter(result.market)
  const markers = useMemo<ChartMarker[]>(() => {
    const withText = result.trades.length <= (isMobile ? 6 : 20) // labels only when they won't overlap
    return result.trades.flatMap((t) => [
      { time: t.entry_time, position: 'belowBar' as const, shape: 'arrowUp' as const, color: UP, text: withText ? '매수' : undefined },
      ...(t.exit_time
        ? [{ time: t.exit_time, position: 'aboveBar' as const, shape: 'arrowDown' as const, color: DOWN, text: withText ? '매도' : undefined }]
        : []),
    ])
  }, [result, isMobile])
  const indicators = useMemo(() => sanitize(result.chart_indicators), [result])
  const navigate = useNavigate()
  const makeBot = () => {
    if (onCreateBot) {
      onCreateBot()
      return
    }
    sessionStorage.setItem(
      PREFILL_KEY,
      JSON.stringify({
        market: result.market,
        symbol: result.symbol,
        strategy: result.strategy,
        params: result.params,
        risk: result.risk,
        market_timing: result.market_timing,
      }),
    )
    navigate('/auto')
  }

  return (
    <>
      <div className="result-head">
        <div className="account-head">
          <h3>{title}</h3>
          <a className="ext-link" href={investingUrl(result.market, result.symbol)} target="_blank" rel="noopener noreferrer" title="Investing.com에서 종목 정보 보기">
            Investing ↗
          </a>
          <div className="spacer" />
          <button
            className="primary"
            onClick={makeBot}
            title="지금 검증한 종목·전략·파라미터 그대로 자동매매 봇 생성 창을 엽니다 (모의 모드·꺼진 상태로 안전하게 시작)"
          >
            이 설정으로 봇 만들기 →
          </button>
        </div>
        <span className="muted">
          {day(result.period.start)} ~ {day(result.period.end)} · 초기 자본 {money(result.capital)} {result.currency} ·{' '}
          {Object.entries(result.params).map(([k, v]) => `${k}=${v}`).join(', ')}
        </span>
      </div>
      {result.warnings.map((w) => (
        <p key={w} className="warn">{w}</p>
      ))}
      {result.execution_stats && (result.execution_stats.realistic || result.execution_stats.tick_round || result.execution_stats.strict_limit_fill || result.live_slippage_applied) && (
        <div
          className="card"
          style={{
            marginBottom: 12,
            padding: '10px 14px',
            borderLeft: '3px solid var(--accent)',
            display: 'flex',
            flexDirection: 'column',
            gap: 6,
          }}
          title="실제 호가 단위, 거래량 대비 주문 비중, 장중 변동폭, 지정가 미체결까지 반영해 계산한 현실적 체결 리포트입니다"
        >
          <div className="row" style={{ justifyContent: 'space-between', alignItems: 'center', flexWrap: 'wrap', gap: 8 }}>
            <strong className="small">
              🎯 현실적 체결 시뮬레이션 리포트
              {result.live_slippage_applied && (
                <span className="badge" style={{ marginLeft: 8 }}>실전 봇 슬리피지 자동 보정 적용</span>
              )}
            </strong>
            <span className="muted small">{result.execution_stats.summary_ko}</span>
          </div>
          <div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fit, minmax(145px, 1fr))', gap: 8 }}>
            <div>
              <div className="muted small">평균 실효 슬리피지</div>
              <div className="small">
                <b>{result.execution_stats.avg_effective_slippage_bps.toFixed(1)} bps</b>{' '}
                <span className="muted">(최대 {result.execution_stats.max_effective_slippage_bps.toFixed(1)})</span>
              </div>
            </div>
            <div>
              <div className="muted small">호가 단위 보정 영향</div>
              <div className="small"><b>{result.execution_stats.avg_tick_impact_bps.toFixed(1)} bps</b></div>
            </div>
            <div>
              <div className="muted small">지정가 미체결 건수</div>
              <div className="small"><b>{result.execution_stats.unfilled_limit_orders}건</b></div>
            </div>
            <div>
              <div className="muted small">최대 거래량 비중</div>
              <div className="small">
                <b>{result.execution_stats.max_volume_participation_pct.toFixed(2)}%</b>
                {result.execution_stats.volume_capped_fills > 0 && (
                  <span className="muted"> (축소 {result.execution_stats.volume_capped_fills}건)</span>
                )}
              </div>
            </div>
            <div>
              <div className="muted small">누적 체결 마찰 비용</div>
              <div className="small"><b>{money(result.execution_stats.total_slippage_cost)} {result.currency}</b></div>
            </div>
          </div>
        </div>
      )}
      <div className="result-grid">
        <MetricsTable strategy={result.metrics} benchmark={result.benchmark} market={result.market} interval={result.interval} />
        <EquityChart points={result.equity} market={result.market} />
      </div>
      <RiskAuditCard audit={result.risk_audit} />
      <TearSheetPanel
        tearsheet={result.tearsheet}
        title={title}
        subtitle={`${day(result.period.start)} ~ ${day(result.period.end)} · 초기 자본 ${money(result.capital)} ${result.currency}`}
      />
      <ChartDiagnosis
        candles={result.candles}
        market={result.market}
        interval={result.interval ?? '1d'}
        activeIndicators={indicators}
      />
      <div className="quant-price-chart">
        <TradingChart
          candles={result.candles}
          market={result.market}
          interval={result.interval ?? '1d'}
          indicators={indicators}
          viewKey={`${result.symbol}:${result.strategy}:${result.period.start}:${JSON.stringify(result.params)}`}
          markers={markers}
          visibleFrom={result.start_index}
          logScale
        />
      </div>
      <TradesTable trades={result.trades} market={result.market} interval={result.interval} />
    </>
  )
}
