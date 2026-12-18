import { useCallback, useEffect, useRef, useState } from 'react'
import { Link, useNavigate } from 'react-router-dom'
import { accountApi, type ConditionalLeg, type ConditionalOrder } from '../api/account'
import { useMarketData } from '../context/MarketDataContext'
import { useMarketResource } from '../hooks/useMarketResource'
import { canSetOco, type OcoHolding } from '../lib/accountSummary'
import { validSymbol } from '../lib/marketDesk'
import SubmissionHistory from '../components/trading/SubmissionHistory'
import OcoDialog from '../components/account/OcoDialog'
import ExposurePanel from '../components/account/ExposurePanel'
import { FeatureGuideBox } from '../components/GuideBox'
import OrdersSection from '../components/trading/OrdersSection'
import { priceFormatter } from '../components/chart/format'
import { FEATURE_GUIDES } from '../lib/featureGuides'

const krw = priceFormatter('KR')
const usd = priceFormatter('US')
const money = (v: number | null | undefined, currency: 'KRW' | 'USD' | null) =>
  v === null || v === undefined || !currency ? '—' : currency === 'KRW' ? `${krw(v)}원` : `$${usd(v)}`
const signed = (v: number | null | undefined, currency: 'KRW' | 'USD' | null) =>
  v === null || v === undefined || !currency ? '—' : `${v > 0 ? '+' : v < 0 ? '-' : ''}${money(Math.abs(v), currency)}`
const pct = (v: number | null | undefined) => (v === null || v === undefined ? '-' : `${v > 0 ? '+' : ''}${v.toFixed(2)}%`)
const cls = (v: number | null | undefined) => (!v ? '' : v > 0 ? 'up' : 'down')

const STATUS: Record<string, string> = {
  WATCHING: '감시 중', PAUSED: '일시정지', ORDERING: '주문 중', ORDERED: '주문 완료', COMPLETED: '완료', EXPIRED: '만료',
  HOLDING: '대기', CANCELED: '취소',
}
const TYPE: Record<string, string> = { SINGLE: '단일', OCO: 'OCO (익절/손절)', OTO: 'OTO (매수 후 매도)' }

function legText(leg: ConditionalLeg | undefined, currency: 'KRW' | 'USD') {
  if (!leg) return '-'
  const side = leg.orderSide === 'SELL' ? '매도' : '매수'
  const trigger = leg.triggerPrice != null ? money(leg.triggerPrice, currency) : leg.targetProfitRate != null ? `수익률 ${leg.targetProfitRate}%` : '-'
  return `${trigger} → ${leg.orderPrice != null ? money(leg.orderPrice, currency) : '시장가'} ${side} · ${STATUS[leg.status] ?? leg.status}`
}

export default function AccountPage() {
  const { brokerRevision } = useMarketData()
  return <AccountView key={brokerRevision} />
}

function AccountView() {
  const navigate = useNavigate()
  const { setActiveMarket, setSelectedForMarket } = useMarketData()
  const [orderStatus, setOrderStatus] = useState<'OPEN' | 'CLOSED'>('OPEN')
  const [costs, setCosts] = useState(true)
  const [oco, setOco] = useState<OcoHolding | null>(null)
  const [notice, setNotice] = useState('')
  const [revision, setRevision] = useState(0)
  const [busy, setBusy] = useState(false)
  const cancelling = useRef(false)
  const { data: summary, error, loading, reload } = useMarketResource('summary', accountApi.summary)
  const isKiwoom = summary?.broker === 'kiwoom'
  const afterCost = !isKiwoom && costs
  const readOrders = useCallback((signal: AbortSignal) => accountApi.conditionalOrders(orderStatus, signal).then(r => r.items), [orderStatus])
  const conditional = useMarketResource(summary?.broker === 'toss' ? orderStatus : null, readOrders)
  const orders = conditional.data
  const refreshOrders = conditional.reload
  const load = useCallback(() => {
    reload()
    refreshOrders()
    setRevision(v => v + 1)
  }, [reload, refreshOrders])

  useEffect(() => {
    let queued: number | undefined
    const awake = () => { if (!document.hidden) load() }
    const onOrder = () => {
      if (queued !== undefined) return
      queued = window.setTimeout(() => {
        queued = undefined
        awake()
      }, 600)
    }
    const t = window.setInterval(awake, 30_000)
    document.addEventListener('visibilitychange', awake)
    window.addEventListener('mt:order-event', onOrder)
    window.addEventListener('mt:order-sent', onOrder)
    return () => {
      window.clearTimeout(queued)
      window.clearInterval(t)
      document.removeEventListener('visibilitychange', awake)
      window.removeEventListener('mt:order-event', onOrder)
      window.removeEventListener('mt:order-sent', onOrder)
    }
  }, [load])

  const cancel = async (o: ConditionalOrder) => {
    if (cancelling.current || !confirm(`${o.symbol} 조건 주문 ${o.conditionalOrderId}을 취소할까요?`)) return
    cancelling.current = true
    setBusy(true)
    try {
      await accountApi.cancelConditional(o.conditionalOrderId)
      setNotice(`${o.symbol} 조건 주문 취소를 요청했습니다. 증권사 내역을 확인하세요.`)
    } catch (e) {
      setNotice(e instanceof Error ? e.message : '취소 결과를 확인할 수 없습니다.')
    } finally {
      cancelling.current = false
      setBusy(false)
      load()
    }
  }

  const h = summary?.holdings
  const mv = afterCost ? h?.marketValue.amountAfterCost : h?.marketValue.amount
  const pl = afterCost ? h?.profitLoss.amountAfterCost : h?.profitLoss.amount
  const plPct = afterCost ? h?.profitLoss.rateAfterCostPct : h?.profitLoss.ratePct
  const nameOf = (sym: string) => h?.items.find((i) => i.symbol === sym)?.name ?? sym

  return (
    <div className="account">
      <div className="account-head">
        <h2>계좌</h2>
        <Link className="positions-link" to="/positions" title="현재 보유한 주식의 가격과 수익률만 모아 봅니다.">실거래 현황 →</Link>
        {summary?.broker && (
          <span className={`status-badge ${isKiwoom && summary.kiwoom_mock ? 'in_review' : 'approved'}`}>
            {isKiwoom ? (summary.kiwoom_mock ? '키움 모의' : summary.kiwoom_mock === false ? '키움 실전' : '키움 · 계좌 구분 확인 필요') : '🏦 토스증권'}
          </span>
        )}
        {isKiwoom ? <span className="muted small">비용 차감 전 · 당일 손익 미제공</span> :
        <label className="check small" title="증권사가 제공하는 예상 매도 비용을 반영합니다. 확인할 수 없는 항목은 비워 둡니다.">
          <input type="checkbox" checked={afterCost} onChange={(e) => setCosts(e.target.checked)} /> 매도 비용(수수료·세금) 차감 후
        </label>}
        <div className="spacer" />
        <button onClick={load} disabled={loading} title="증권사에서 최신 보유 종목·예수금·조건주문 상태를 즉시 다시 불러옵니다">
          {loading ? '불러오는 중…' : '새로고침'}
        </button>
      </div>
      <FeatureGuideBox guide={FEATURE_GUIDES.account} />
      {error && <p role="alert" className="error">{error} {summary ? '이전 조회 결과입니다.' : <Link to="/settings">증권사 연결 설정</Link>}</p>}
      {notice && <p role="status">{notice}</p>}
      <SubmissionHistory revision={revision} />

      {h && summary && (
        <div className="stat-tiles">
          <div className="stat-tile">
            <span className="muted small">총 평가금액</span>
            <b>{money(mv?.krw, 'KRW')}</b>
            {mv?.usd != null && <span className="small">{money(mv.usd, 'USD')}</span>}
          </div>
          <div className="stat-tile">
            <span className="muted small">총 손익</span>
            <b className={cls(pl?.krw)}>{signed(pl?.krw, 'KRW')}</b>
            <span className={`small ${cls(plPct)}`}>{pct(plPct)}{pl?.usd != null && ` · ${signed(pl.usd, 'USD')}`}</span>
          </div>
          <div className="stat-tile">
            <span className="muted small">오늘 손익</span>
            <b className={cls(h.dailyProfitLoss.amount.krw)}>{signed(h.dailyProfitLoss.amount.krw, 'KRW')}</b>
            <span className={`small ${cls(h.dailyProfitLoss.ratePct)}`}>{pct(h.dailyProfitLoss.ratePct)}</span>
          </div>
          <div className="stat-tile">
            <span className="muted small">매수 가능 금액</span>
            <b>{money(summary.buying_power.KRW, 'KRW')}</b>
            <span className="small">{money(summary.buying_power.USD, 'USD')}</span>
          </div>
        </div>
      )}

      {h && <>
      <ExposurePanel items={h.items} />
      <h4>보유 종목 ({h.items.length})</h4>
      <div className="trades-wrap">
        <table className="trades holdings cards">
          <thead>
            <tr>
              <th>종목</th>
              <th>보유</th>
              <th>평균단가</th>
              <th>현재가</th>
              <th>평가금액</th>
              <th>손익</th>
              <th>수익률</th>
              <th>오늘</th>
              <th />
            </tr>
          </thead>
          <tbody>
            {h.items.map((it, index) => {
              const p = afterCost ? it.profitLoss.amountAfterCost : it.profitLoss.amount
              const r = afterCost ? it.profitLoss.rateAfterCostPct : it.profitLoss.ratePct
              const market = it.currency === 'KRW' ? 'KR' : it.currency === 'USD' ? 'US' : null
              const jump = () => {
                if (!market) return
                setActiveMarket(market)
                setSelectedForMarket(market, { market, symbol: it.symbol, name: it.name })
                navigate('/desk')
              }
              return (
                <tr key={`${it.currency}:${it.symbol}:${index}`}>
                  <td className="card-title">
                    {market && validSymbol(market, it.symbol)
                      ? <button type="button" className="link" onClick={jump} title="이 종목의 가격, 뉴스, 공시, 재무를 엽니다.">{it.name}</button>
                      : <b>{it.name}</b>} <span className="muted small">{it.symbol}</span>
                  </td>
                  <td data-label="보유">{it.quantity.toLocaleString()}</td>
                  <td data-label="평균단가">{money(it.averagePurchasePrice, it.currency)}</td>
                  <td data-label="현재가">{money(it.lastPrice, it.currency)}</td>
                  <td data-label="평가금액">{money(afterCost ? it.marketValue.amountAfterCost : it.marketValue.amount, it.currency)}</td>
                  <td data-label="손익" className={cls(p)}>{signed(p, it.currency)}</td>
                  <td data-label="수익률" className={cls(r)}>{pct(r)}</td>
                  <td data-label="오늘" className={cls(it.dailyProfitLoss.ratePct)}>{pct(it.dailyProfitLoss.ratePct)}</td>
                  <td className="card-actions">
                    {!error && canSetOco(summary, it) && <button
                      className="link"
                      title={`${it.name}의 익절·손절 조건을 입력합니다. 지정가는 체결되지 않을 수 있습니다.`}
                      onClick={() => setOco(it)}
                    >
                      익절·손절
                    </button>}
                  </td>
                </tr>
              )
            })}
            {h && !h.items.length && (
              <tr><td colSpan={9} className="muted">보유 종목이 없습니다.</td></tr>
            )}
          </tbody>
        </table>
      </div>

      </>}
      <OrdersSection nameOf={nameOf} revision={revision} />

      {summary?.broker === 'toss' && <>

      <div className="account-head">
        <h4>조건 주문</h4>
        <div className="tabs">
          {(['OPEN', 'CLOSED'] as const).map((s) => (
            <button
              key={s}
              className={orderStatus === s ? 'active' : ''}
              title={s === 'OPEN' ? '현재 토스증권 서버가 목표가·손절가를 실시간 감시 중인 조건주문을 봅니다' : '이미 발동되었거나 만료·취소되어 끝난 조건주문 내역을 봅니다'}
              onClick={() => setOrderStatus(s)}
            >
              {s === 'OPEN' ? '진행 중' : '종료'}
            </button>
          ))}
        </div>
        <span className="muted small">토스증권 앱에서 만든 조건 주문도 함께 보입니다.</span>
      </div>
      {conditional.error && <p role="alert" className="error">{conditional.error}{orders && ' 이전 조회 결과입니다.'}</p>}
      {conditional.loading && !orders && <p className="muted small">조건 주문 확인 중…</p>}
      <div className="trades-wrap">
        <table className="trades left-first cards">
          <thead>
            <tr>
              <th>종목</th>
              <th>유형</th>
              <th>상태</th>
              <th>수량</th>
              <th>조건 1</th>
              <th>조건 2</th>
              <th>만료일</th>
              <th />
            </tr>
          </thead>
          <tbody>
            {orders?.map((o) => {
              const currency = o.market === 'KR' ? 'KRW' : 'USD'
              return (
                <tr key={o.conditionalOrderId}>
                  <td className="card-title"><b>{nameOf(o.symbol)}</b> <span className="muted small">{o.symbol}</span></td>
                  <td data-label="유형">{TYPE[o.type] ?? o.type}</td>
                  <td data-label="상태">{STATUS[o.status] ?? o.status}</td>
                  <td data-label="수량">{o.quantity.toLocaleString()}</td>
                  <td data-label="조건 1">{legText(o.first, currency)}</td>
                  <td data-label="조건 2">{legText(o.second, currency)}</td>
                  <td data-label="만료일">{o.expireDate ?? '-'}</td>
                  <td className="card-actions">
                    {(o.status === 'WATCHING' || o.status === 'PAUSED') && (
                      <button className="link danger-link" disabled={busy || !!conditional.error} title="감시 중인 이 조건주문을 취소합니다" onClick={() => cancel(o)}>취소</button>
                    )}
                  </td>
                </tr>
              )
            })}
            {orders && !orders.length && !conditional.error && (
              <tr><td colSpan={8} className="muted">{orderStatus === 'OPEN' ? '진행 중인' : '종료된'} 조건 주문이 없습니다.</td></tr>
            )}
          </tbody>
        </table>
      </div>
      {oco && <OcoDialog holding={oco} onClose={() => setOco(null)}
        onDone={id => setNotice(`조건 주문 접수됨 (${id}). 진행 상태는 조건 주문 내역에서 확인하세요.`)} />}
      </>}
    </div>
  )
}
