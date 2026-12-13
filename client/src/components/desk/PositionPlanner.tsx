import { useMemo, useState } from 'react'
import type { Market, WatchItem, WatchQuote } from '../../api/types'
import { useDailyBars } from '../../hooks/useDailyBars'
import { dateLabel, priceSignals } from '../../lib/deskAnalytics'
import { priceOf, quoteTime } from '../../lib/marketDesk'
import { blankPlan, formatUnits, positionSize, type PlanInput, type PositionPlan } from '../../lib/positionSize'
import { sourceName } from '../../lib/researchHub'
import { priceFormatter } from '../chart/format'
import './tools.css'

function sample(market: Market): PlanInput {
  const amounts = market === 'KR'
    ? { cash: '5,000,000', budget: '100,000', entry: '50,000', stop: '48,000', target: '55,000' }
    : { cash: '5,000', budget: '100', entry: '100', stop: '96', target: '110' }
  return { ...amounts, commission: '0.1', tax: '0.2', slippage: '0.1', gap: '5' }
}

function RangeNote({ stock, plan }: { stock: WatchItem; plan: PositionPlan }) {
  const { data } = useDailyBars(stock.market, [stock.symbol])
  const entry = data?.[0]
  const candles = entry?.data?.candles
  const signals = useMemo(() => candles ? priceSignals(candles) : null, [candles])
  const bar = candles?.at(-1)
  const atr = signals?.atr
  if (entry?.error || !bar || !atr || atr <= 0) return null
  const gap = Number(plan.entry - plan.stop) / 10 ** plan.priceDigits
  return (
    <p className="desk-note">
      {stock.symbol}의 최근 14일 평균 변동폭(ATR)은 {priceFormatter(stock.market)(atr)}{stock.market === 'KR' ? '원' : '달러'}입니다.
      입력한 매수가와 손절가의 차이는 이 폭의 {(gap / atr).toFixed(2)}배입니다. · {sourceName(entry?.data?.provider)} {dateLabel(bar.time)} 기준
    </p>
  )
}

function PlanResults({ plan: p, stock, example }: { plan: PositionPlan; stock: WatchItem; example: boolean }) {
  const unit = stock.market === 'KR' ? '원' : '달러'
  const money = (v: bigint, plus = false) => (plus && v > 0n ? '+' : '') + formatUnits(v, p.moneyDigits) + unit
  const price = (v: bigint) => formatUnits(v, p.priceDigits).replace(/(\.\d{2})00$/, '$1') + unit
  const qty = (n: bigint) => formatUnits(n, 0) + '주'
  const scenarios = [
    { label: '목표가에 매도', value: p.atTarget, price: p.target },
    { label: '손절가에 매도', value: p.atStop, price: p.stop },
    { label: '추가 하락 후 매도', value: p.atGap, price: p.gapPrice },
  ]
  const maxValue = Math.max(1, ...scenarios.map(s => Math.abs(Number(s.value))))
  return (
    <section className="size-results" aria-label="예상 수량과 순손익">
      <div className="size-total">
        <div><small>{example ? '연습용 수량' : '두 한도 안에서 살 수 있는 수량'}</small><b>{qty(p.quantity)}</b></div>
        <div><small>매수에 필요한 금액</small><strong>{money(p.cost)}</strong></div>
      </div>
      <p className="desk-note">현금 기준 {qty(p.byCash)} · 손실 기준 {qty(p.byLoss)} 중 작은 수량입니다.</p>
      {p.quantity === 0n ? <p className="desk-warning">입력한 조건으로는 1주도 살 수 없습니다.</p> : <>
        <div className="size-scenarios">
          <header><strong>매도 시 순손익</strong><small>가격 차이와 비용 반영</small></header>
          {scenarios.map(s => <div key={s.label} className="size-outcome">
            <div>{s.label}<small>{price(s.price)}</small></div>
            <span className="size-track" aria-hidden="true">
              <i className={s.value > 0n ? 'positive' : 'negative'} style={{ width: Math.abs(Number(s.value)) * 50 / maxValue + '%' }} />
            </span>
            <b className={s.value > 0n ? 'up' : s.value < 0n ? 'down' : ''}>{money(s.value, true)}</b>
          </div>)}
        </div>
        {p.excessLoss > 0n && <p className="desk-warning">추가 하락 가정에서 손실 예산을 {money(p.excessLoss)} 초과합니다.</p>}
        {p.atTarget <= 0n && <p className="desk-warning">목표가에 팔아도 비용을 반영하면 이익이 남지 않습니다.</p>}
      </>}
      <dl className="size-breakdown">
        <div><dt>손익분기 매도가</dt><dd>{price(p.breakEven)}</dd></div>
        <div><dt>손실 대비 목표 이익</dt><dd>{p.rewardRatio > 0 && p.quantity > 0n ? p.rewardRatio.toFixed(2) + '배' : '—'}</dd></div>
        <div><dt>매수 후 남는 현금</dt><dd>{money(p.cashLeft)}</dd></div>
        <div><dt>목표가까지 비용·가격 차이</dt><dd>{money(p.targetCosts)}</dd></div>
      </dl>
      {!example && <RangeNote stock={stock} plan={p} />}
    </section>
  )
}
interface PlannerProps {
  stock: WatchItem
  quote?: WatchQuote
  stale: boolean
}

export default function PositionPlanner({ stock, quote, stale }: PlannerProps) {
  const [input, setInput] = useState(blankPlan)
  const [example, setExample] = useState(false)
  const [basis, setBasis] = useState('')
  const market = stock.market
  const unit = market === 'KR' ? '원' : '달러'
  const latest = !stale && quote?.symbol === stock.symbol && quote.market === market ? priceOf(quote) : null
  const plan = useMemo(() => positionSize(market, input), [market, input])
  const any = [input.cash, input.budget, input.entry, input.stop, input.target].some(Boolean)
  const change = (key: keyof PlanInput, value: string) => {
    setInput(prev => ({ ...prev, [key]: value }))
    if (key === 'entry') setBasis('')
  }
  const fill = (demo: boolean) => {
    setExample(demo)
    setInput(demo ? sample(market) : blankPlan)
    setBasis('')
  }
  const apply = () => {
    if (latest == null) return
    change('entry', String(latest))
    setBasis(`${sourceName(quote?.provider)} · 한국 ${quoteTime(quote?.receivedAt)} 조회 가격을 고정했습니다.`)
  }
  const field = (key: keyof PlanInput, label: string, hint: string, percent = false) => {
    const bad = any && !plan.ok && plan.field === key && !!input[key].trim()
    return (
      <label className="size-field" title={hint}>
        <span>{label}</span>
        <span className="size-input">
          <input value={input[key]} aria-label={label} autoComplete="off" inputMode={market === 'KR' && !percent ? 'numeric' : 'decimal'}
            onChange={e => change(key, e.target.value)} aria-invalid={bad} maxLength={30} placeholder={percent ? '0' : '직접 입력'} />
          <small>{percent ? '%' : unit}</small>
        </span>
      </label>
    )
  }
  return (
    <article className="desk-card position-planner">
      <header className="desk-card-head">
        <h3>매수 수량 계산 <small>{stock.symbol} · {unit}</small></h3>
        <button type="button" onClick={() => fill(true)}>예시 채우기</button>
        <button type="button" onClick={() => fill(false)}>초기화</button>
      </header>
      <p className="desk-note">입력한 현금과 손실 예산으로 계산만 합니다. 계좌에서 돈이 빠져나가거나 주문이 전송되지 않습니다.</p>
      {example && <p role="status" className="desk-warning">연습용 숫자를 사용 중입니다. 실제 시세나 세율과 다를 수 있습니다. 직접 계산하려면 초기화하세요.</p>}
      <div className="size-layout">
        <div className="size-form">
          <div className="size-grid">
            {field('cash', '투자할 현금', '이 거래에 쓸 수 있는 현금입니다.')}
            {field('budget', '감수할 손실', '손절가에 팔 때 감수할 금액입니다. 실제 손실은 더 클 수 있습니다.')}
          </div>
          <div className="size-grid size-entry">
            {field('entry', '매수 예상가', '한 주당 매수하고 싶은 가격입니다.')}
            <button type="button" onClick={apply} disabled={latest == null}
              title="현재 보이는 시세를 매수가에 한 번만 넣습니다. 이후 시세가 바뀌어도 계산은 유지됩니다.">
              {quote?.provider === 'mock' ? '모의 시세 적용' : '현재가 적용'}
            </button>
          </div>
          {basis && <small>{basis}</small>}
          <div className="size-grid">
            {field('stop', '손절 예상가', '매수 후 주가가 떨어져 손실을 감수하고 팔려는 가격입니다.')}
            {field('target', '목표 매도가', '주가가 올랐을 때 팔고 싶은 가격입니다.')}
          </div>
          <div className="size-grid size-costs">
            {field('commission', '한쪽 수수료', '매수와 매도 때 각각 같은 비율의 수수료가 든다고 가정합니다.', true)}
            {field('tax', '매도 세금', '매도 대금에만 적용할 세율입니다. 실제 조건에 맞춰 입력하세요.', true)}
            {field('slippage', '불리한 가격 차이', '매수가가 더 높고 매도가가 더 낮아지는 비율을 각각 적용합니다.', true)}
            {field('gap', '손절가에서 추가 하락', '가격이 급락해 예정한 손절가보다 낮은 가격에서 팔릴 때를 가정합니다.', true)}
          </div>
          <small>비용의 기본값은 0%입니다. 증권사와 상품의 실제 비용을 입력하세요.</small>
        </div>
        {plan.ok ? <PlanResults stock={stock} plan={plan.value} example={example} /> :
          <div className="size-results empty">
            <strong>{any ? '입력값을 확인하세요' : '투자할 금액과 주가를 입력하세요'}</strong>
            <p role="status" className="desk-note">{any ? plan.error : '매수할 수량과 목표·손절·추가 하락 시 예상 손익이 여기에 나옵니다.'}</p>
          </div>}
      </div>
      <details className="desk-help">
        <summary>계산 방법과 주의점</summary>
        <p>현금을 한 주 매수 비용으로 나눈 수량과 손실 예산을 한 주 손절 손실로 나눈 수량 중 작은 쪽을 씁니다. 소수점 아래 수량은 버립니다.</p>
        <p>매수 가격에는 불리한 가격 차이를 더하고, 매도 가격에서는 뺍니다. 매수·매도 대금에 수수료를 각각 적용하고 매도 대금에서만 세금을 뺍니다. 추가 하락은 손절가에서 먼저 차감합니다.</p>
        <p>합산 후 원·센트 단위로 비용과 손실은 올리고 이익은 내립니다. 손익분기점은 예상 비용을 회수할 수 있는 표시 가격입니다. 실제 호가 단위, 환율, 최소 수수료와 양도소득세는 반영하지 않습니다.</p>
        <p>현금 매수만 가정합니다. 급격한 가격 변동, 거래 정지, 주문 미체결로 실제 손실이 예상보다 클 수 있습니다.</p>
      </details>
    </article>
  )
}
