import { useEffect, useState } from 'react'
import { useNavigate } from 'react-router-dom'
import { PREFILL_KEY } from '../../api/autotrade'
import {
  quantApi,
  type DiscreteAllocationResult,
  type PortfolioBacktestResult,
  type PortfolioModelMeta,
} from '../../api/quant'
import { investingUrl } from '../../lib/externalLinks'
import { priceFormatter } from '../chart/format'
import { day } from './BacktestView'
import EquityChart from './EquityChart'
import MetricsTable from './MetricsTable'
import RiskAuditCard from './RiskAuditCard'
import TearSheetPanel from './TearSheetPanel'

const REBAL_LABEL: Record<string, string> = {
  monthly: '매월 초',
  quarterly: '분기 초',
  yearly: '매년 초',
  drift: '비중 편차 이탈 시',
}

export default function PortfolioView({ result, model }: { result: PortfolioBacktestResult; model?: PortfolioModelMeta }) {
  const navigate = useNavigate()
  const money = priceFormatter(result.market)
  const nameOf = (sym: string) => result.assets.find((a) => a.symbol === sym)?.name || sym
  const [allocCapital, setAllocCapital] = useState<number>(result.capital)
  const [alloc, setAlloc] = useState<DiscreteAllocationResult | null>(result.discrete_allocation ?? null)
  const [allocBusy, setAllocBusy] = useState(false)
  const [allocErr, setAllocErr] = useState('')

  useEffect(() => {
    setAllocCapital(result.capital)
    setAlloc(result.discrete_allocation ?? null)
    setAllocErr('')
  }, [result])

  const recalcDiscrete = async () => {
    if (!allocCapital || allocCapital <= 0) return
    setAllocBusy(true)
    setAllocErr('')
    try {
      const names = Object.fromEntries(result.assets.map((a) => [a.symbol, a.name || a.symbol]))
      const res = await quantApi.portfolioAllocate({
        market: result.market,
        capital: allocCapital,
        weights: result.current_weights,
        prices: result.latest_prices,
        names,
      })
      setAlloc(res)
    } catch (e) {
      setAllocErr((e as Error).message)
    } finally {
      setAllocBusy(false)
    }
  }

  const makeBot = () => {
    sessionStorage.setItem(
      PREFILL_KEY,
      JSON.stringify({
        kind: 'rebalance',
        market: result.market,
        model: result.model,
        assets: result.assets,
        params: result.params,
        rebalance: result.rebalance,
        drift_pct: result.drift_pct,
        capital: result.capital,
      }),
    )
    navigate('/auto')
  }

  const weights = Object.entries(result.current_weights).sort((a, b) => b[1] - a[1])

  return (
    <>
      <div className="result-head">
        <div className="account-head">
          <h3>{model?.name ?? result.model} · 포트폴리오 백테스트</h3>
          <div className="spacer" />
          <button
            className="primary"
            onClick={makeBot}
            title="지금 실험한 자산배분 이론과 편입 종목 그대로 리밸런싱 자동매매 봇 생성 창을 엽니다 (모의 모드·꺼진 상태로 시작)"
          >
            이 포트폴리오로 리밸런싱 봇 만들기 →
          </button>
        </div>
        <span className="muted">
          {day(result.period.start)} ~ {day(result.period.end)} · 초기 자본 {money(result.capital)} {result.currency} ·{' '}
          리밸런싱: {REBAL_LABEL[result.rebalance] ?? result.rebalance}
          {result.rebalance === 'drift' ? ` (±${result.drift_pct}%)` : ''} · 총 {result.metrics.rebalances}회 리밸런싱
        </span>
      </div>
      {result.warnings.map((w) => (
        <p key={w} className="warn">{w}</p>
      ))}

      <div className="result-grid">
        <MetricsTable strategy={result.metrics} benchmark={result.benchmark} market={result.market} />
        <EquityChart points={result.equity} market={result.market} />
      </div>
      <RiskAuditCard audit={result.risk_audit} />
      <TearSheetPanel
        tearsheet={result.tearsheet}
        title={`${model?.name ?? result.model} · 포트폴리오 백테스트`}
        subtitle={`${day(result.period.start)} ~ ${day(result.period.end)} · 초기 자본 ${money(result.capital)} ${result.currency}`}
      />

      <div className="panel">
        <h4>최신 목표 비중 (자산별)</h4>
        <div className="alloc-bars">
          {weights.map(([sym, pct]) => (
            <div key={sym} className="alloc-row">
              <span className="alloc-sym">
                <b>{sym}</b> <span className="muted small">{nameOf(sym) !== sym ? nameOf(sym) : ''}</span>{' '}
                <a className="ext-link" href={investingUrl(result.market, sym)} target="_blank" rel="noopener noreferrer">↗</a>
              </span>
              <div className="alloc-track"><i style={{ width: `${Math.min(100, Math.max(0, pct))}%` }} /></div>
              <span className="alloc-pct">{pct.toFixed(1)}%</span>
            </div>
          ))}
        </div>
      </div>

      {alloc && alloc.items.length > 0 && (
        <div className="panel" title="목표 비중을 실제 계좌 금액에 맞출 때 남는 현금을 최소화하고 비중 오차를 줄이도록 종목별 정확한 매수 주수를 계산합니다">
          <div className="row" style={{ justifyContent: 'space-between', alignItems: 'center', flexWrap: 'wrap', gap: 8, marginBottom: 8 }}>
            <div>
              <h4 style={{ margin: 0 }}>🧮 실전 정수 매수 주수 계산기 (Discrete Allocation)</h4>
              <span className="muted small">{alloc.summary_ko}</span>
            </div>
            <div className="row" style={{ gap: 6, alignItems: 'center' }}>
              <span className="muted small">투자 금액 ({alloc.currency})</span>
              <input
                type="number"
                min={1}
                step={result.market === 'KR' ? 100000 : 100}
                value={allocCapital}
                style={{ width: 130 }}
                onChange={(e) => setAllocCapital(Number(e.target.value))}
              />
              <button type="button" className="small" disabled={allocBusy} onClick={recalcDiscrete}>
                {allocBusy ? '계산 중…' : '주수 다시 계산'}
              </button>
            </div>
          </div>
          {allocErr && <p className="error small">{allocErr}</p>}
          <div className="stat-tiles" style={{ marginBottom: 10 }}>
            <div className="stat-tile">
              <span className="muted small">실제 매수 합계</span>
              <b>{money(alloc.invested_amount)} {alloc.currency}</b>
            </div>
            <div className="stat-tile">
              <span className="muted small">남는 현금</span>
              <b>{money(alloc.leftover_cash)} {alloc.currency}</b>
              {alloc.cash_saved > 1 && (
                <span className="small up">단순 내림 대비 {money(alloc.cash_saved)} 절약</span>
              )}
            </div>
            <div className="stat-tile">
              <span className="muted small">자금 활용률</span>
              <b className="up">{alloc.cash_utilization_pct.toFixed(1)}%</b>
            </div>
            <div className="stat-tile">
              <span className="muted small">목표 대비 비중 오차</span>
              <b>±{alloc.tracking_error_pct.toFixed(2)}%p</b>
            </div>
          </div>
          <div className="trades-wrap">
            <table className="trades left-first">
              <thead>
                <tr>
                  <th>종목</th>
                  <th>기준가</th>
                  <th>목표 비중</th>
                  <th>최적 매수 주수</th>
                  <th>예상 매수액</th>
                  <th>실제 비중 (오차)</th>
                </tr>
              </thead>
              <tbody>
                {alloc.items.map((it) => {
                  const extra = it.shares - it.naive_shares
                  return (
                    <tr key={it.symbol}>
                      <td>
                        <b>{it.name}</b> <span className="muted small">({it.symbol})</span>
                      </td>
                      <td>{money(it.price)}</td>
                      <td>{it.target_weight_pct.toFixed(1)}%</td>
                      <td>
                        <b>{it.shares.toLocaleString()}주</b>
                        {extra !== 0 && (
                          <span className={`small ${extra > 0 ? 'up' : 'down'}`} style={{ marginLeft: 4 }}>
                            ({extra > 0 ? '+' : ''}{extra})
                          </span>
                        )}
                      </td>
                      <td>{money(it.amount)}</td>
                      <td>
                        {it.actual_weight_pct.toFixed(1)}%{' '}
                        <span className="muted small">({it.weight_diff_pct >= 0 ? '+' : ''}{it.weight_diff_pct.toFixed(1)}%p)</span>
                      </td>
                    </tr>
                  )
                })}
              </tbody>
            </table>
          </div>
        </div>
      )}

      <h4>리밸런싱 이력 ({result.rebalances.length}회)</h4>
      <div className="trades-wrap">
        <table className="trades left-first">
          <thead>
            <tr>
              <th>날짜</th>
              <th>사유</th>
              <th>목표 비중</th>
              <th>주문 수</th>
              <th>회전율</th>
            </tr>
          </thead>
          <tbody>
            {[...result.rebalances].reverse().slice(0, 60).map((r, idx) => (
              <tr key={`${r.date}-${idx}`}>
                <td>{r.date}</td>
                <td className="small">{r.reason}</td>
                <td className="small muted">
                  {Object.entries(r.weights)
                    .sort((a, b) => b[1] - a[1])
                    .map(([s, w]) => `${s} ${w.toFixed(0)}%`)
                    .join(' · ')}
                </td>
                <td>{r.trades}건</td>
                <td>{r.turnover_pct.toFixed(1)}%</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </>
  )
}
