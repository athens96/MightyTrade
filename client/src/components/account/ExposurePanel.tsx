import { useMemo, useState } from 'react'
import type { Holding } from '../../api/account'
import { exposure, reprice, type Currency, type Exposure } from '../../lib/exposure'
import { signed } from '../../lib/marketDesk'
import './exposure.css'

const colors = ['#54d4c6', '#89aafa', '#c59af5', '#ecc179', '#accc76', '#577087']
const labels = { KRW: '원화', USD: '달러' }
const cash = (value: number, currency: Currency) => currency === 'KRW'
  ? Math.round(value).toLocaleString('ko-KR') + '원'
  : '$' + value.toLocaleString('en-US', { minimumFractionDigits: 2, maximumFractionDigits: 2 })

function Breakdown({ group }: { group: Exposure }) {
  const [open, setOpen] = useState(false)
  const [symbol, setSymbol] = useState<string | null>(null)
  const [shock, setShock] = useState(-10)
  const { currency, positions, total, estimated } = group
  const money = (n: number) => cash(n, currency)
  const preview = reprice(group, symbol, shock)
  const top = positions.slice(0, 5)
  const other = positions.slice(5).reduce((sum, p) => sum + p.weight, 0)
  const selected = positions.find(p => p.symbol === symbol)

  return (
    <>
      <div className="exposure-summary">
        <b>{money(total)}</b>
        <span>가장 큰 비중 · {positions[0].name} {positions[0].weight.toFixed(1)}%</span>
        <button type="button" aria-expanded={open} aria-controls="shock-panel" onClick={() => setOpen(prev => !prev)}>
          가격 변동 계산 {open ? '접기' : '열기'}
        </button>
      </div>
      <div className="exposure-track" aria-hidden="true">
        {top.map((p, i) => <i key={p.symbol} style={{ width: p.weight + '%', background: colors[i] }} />)}
        {other > 0 && <i style={{ width: other + '%', background: colors[5] }} />}
      </div>
      <div className="exposure-key">
        {top.map((p,i) => <button type="button" key={p.symbol} aria-pressed={open && symbol === p.symbol}
          onClick={() => { setOpen(true); setSymbol(p.symbol) }}
          title={`${p.symbol} · ${money(p.amount)} · 이 종목만 변할 때의 평가액을 계산합니다.`}>
          <i style={{ background: colors[i] }} /><span>{p.name}</span>
          <b>{p.weight.toFixed(1)}%</b>
        </button>)}
        {other > 0 && <span><i style={{ background: colors[5] }} />그 외 {positions.length-5}종목 {other.toFixed(1)}%</span>}
      </div>
      {open && <div id="shock-panel" className="exposure-scenario">
        <div className="exposure-entry">
          <label>가격이 바뀌는 종목
            <select aria-label="가격이 바뀌는 종목" value={symbol ?? ''} onChange={e => setSymbol(e.target.value || null)}>
              <option value="">{labels[currency]} 보유 종목 전체</option>
              {symbol && !selected && <option value={symbol} disabled>잔고에 없는 종목</option>}
              {positions.map(p => <option key={p.symbol} value={p.symbol}>{p.name} ({p.symbol}) · {p.weight.toFixed(1)}%</option>)}
            </select>
          </label>
          <label>가격 변화 가정 <b>{signed(shock, '%', 0)}</b>
            <input type="range" min="-100" max="100" step="1" aria-label="가격 변화 가정" aria-valuetext={signed(shock,'% ',0)}
              value={shock} onChange={e => setShock(Number(e.target.value))} />
          </label>
          <div className="exposure-presets">
            {[-20, -10, -5, 0, 5, 10].map(n => <button key={n} type="button"
              aria-pressed={n === shock} onClick={() => setShock(n)}>{signed(n, '%', 0)}</button>)}
          </div>
        </div>
        {preview ? <div className="exposure-outcome">
          <span className="muted small">{selected?.name ?? labels[currency] + ' 종목 전체'} 가격이 {signed(shock, '%', 0)} 변하면</span>
          <strong>{money(preview.after)}</strong>
          <b className={preview.change > 0 ? 'up' : preview.change < 0 ? 'down' : ''}>
            {preview.change > 0 ? '+' : preview.change < 0 ? '-' : ''}{money(Math.abs(preview.change))}
            {' '}({signed(preview.percent)})
          </b>
          <span className="muted small">선택한 통화의 보유 주식 전체 평가액 변화</span>
        </div> : <p className="warn small">보유 목록이 바뀌었습니다. 계산할 종목을 다시 선택하세요.</p>}
      </div>}
      <p className="muted small">비용 차감 전 주식 평가액만 사용합니다. 현금·환율·매매 비용은 제외합니다.
        {estimated > 0 && ` ${estimated}종목의 평가액은 수량과 현재가로 추정했습니다.`}
        {open && ' 지정한 주가만 바뀐다고 가정한 예시입니다.'}</p>
    </>
  )
}

export default function ExposurePanel({ items }: { items: Holding[] }) {
  const groups = useMemo(() => exposure(items), [items])
  const [selected, setSelected] = useState<Currency>('KRW')
  const currencies = (['KRW', 'USD'] as const).filter(c => groups[c].positions.length)
  const currency = currencies.find(c => c === selected) ?? currencies[0]
  if (!items.length) return null
  return (
    <section className="exposure-panel" aria-label="보유 비중과 가격 변동 계산">
      <header className="account-head">
        <h4>통화별 보유 비중</h4>
        <div className="tabs">
          {currencies.map(c => <button type="button" key={c} aria-pressed={c === currency}
            className={c === currency ? 'active' : ''} onClick={() => setSelected(c)}>
            {labels[c]} {groups[c].positions.length}종목
          </button>)}
        </div>
      </header>
      {groups.omitted > 0 && <p className="warn small">통화나 평가액을 확인할 수 없거나 양수 보유분이 아닌 {groups.omitted}건은 제외했습니다.</p>}
      {currency && <Breakdown key={currency} group={groups[currency]} />}
    </section>
  )
}
