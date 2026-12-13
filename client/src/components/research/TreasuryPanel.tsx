import { useState } from 'react'
import { officialApi, type YieldCurve } from '../../api/official'
import { useMarketResource } from '../../hooks/useMarketResource'
import { formatBp } from '../../lib/official'
import { OfficialPanel } from './OfficialPanels'

function percent(value: number | null) {
  return value == null ? '—' : `${value.toFixed(2)}%`
}

const WIDTH = 600
const HEIGHT = 216
const LEFT = 52
const RIGHT = WIDTH - 26
const TOP = 16
const BOTTOM = HEIGHT - 32
type Reference = 'comparison' | 'previous'

function CurvePlot({ curve, reference, index, select }: {
  curve: YieldCurve
  reference: Reference
  index: number
  select: (index: number) => void
}) {
  const { points } = curve
  const values = points.flatMap(p => [p.rate, p[reference]]).filter(v => v !== null)
  if (!values.length) return <p className="official-note">표시할 금리가 없습니다.</p>
  const min = Math.min(...values)
  const max = Math.max(...values)
  const pad = Math.max(0.04, (max - min) * 0.15)
  const low = min - pad
  const high = max + pad
  const x = (i: number) => LEFT + i * (RIGHT - LEFT) / (points.length - 1)
  const y = (value: number) => TOP + (high - value) * (BOTTOM - TOP) / (high - low)
  const selected = points[index]
  const path = (key: Reference | 'rate') => points.map((p, i) => {
    const value = p[key]
    if (value === null) return ''
    return `${i === 0 || points[i - 1][key] === null ? 'M' : 'L'}${x(i)} ${y(value)}`
  }).join(' ')

  return (
    <svg className="yield-plot" role="img" aria-label="만기별 금리 비교. 아래 표에서 각 금리를 확인할 수 있습니다."
      viewBox={`0 0 ${WIDTH} ${HEIGHT}`}
      onPointerMove={e => {
        const bounds = e.currentTarget.getBoundingClientRect()
        const px = (e.clientX - bounds.left) * WIDTH / bounds.width
        select(Math.max(0, Math.min(points.length - 1, Math.round((px - LEFT) * (points.length - 1) / (RIGHT - LEFT)))))
      }}>
      {[0, 1, 2, 3, 4].map(i => {
        const level = low + i / 4 * (high - low)
        return <g key={i}>
          <line x1={LEFT} x2={RIGHT} y1={y(level)} y2={y(level)} stroke="#273443" />
          <text x={LEFT - 8} y={y(level) + 4} textAnchor="end">{level.toFixed(2)}</text>
        </g>
      })}
      <line x1={x(index)} x2={x(index)} y1={TOP} y2={BOTTOM} stroke="#96a8c0" strokeDasharray="3 4" />
      <path d={path(reference)} fill="none" stroke="#a1adc4" strokeDasharray="6 4" strokeWidth={2} />
      <path d={path('rate')} fill="none" stroke="#42dac5" strokeWidth={2.5} strokeLinejoin="round" />
      {points.map((p, i) => <g key={p.term}>
        {p.rate !== null && <circle cx={x(i)} cy={y(p.rate)} r={i === index ? 5 : 3} fill="#42dac5" />}
        {(i % 3 === 0 && i < points.length - 2 || i === points.length - 1) &&
          <text x={x(i)} y={BOTTOM + 21} textAnchor="middle">{p.term}</text>}
      </g>)}
      {selected[reference] !== null && <circle cx={x(index)} cy={y(selected[reference])} r={4} fill="#a1adc4" />}
    </svg>
  )
}

function Curve({ data }: { data: YieldCurve }) {
  const [selection, setSelection] = useState('10년')
  const [period, setPeriod] = useState<Reference>('previous')
  const reference = data.comparison_date ? period : 'previous'
  const index = Math.max(0, data.points.findIndex(p => p.term === selection))
  const point = data.points[index]
  const date = reference === 'comparison' ? data.comparison_date : data.previous_date
  const late = Date.now() - Date.parse(data.date) > 5 * 86_400_000

  return (
    <>
      <div className="yield-facts">
        <div><span>10년 − 2년</span><strong>{formatBp(data.spread_10y_2y_bp)}</strong></div>
        <div><span>10년 − 3개월</span><strong>{formatBp(data.spread_10y_3m_bp)}</strong></div>
        <div><span>{point.term} · 직전 대비</span><strong>{formatBp(point.change_bp)}</strong></div>
      </div>
      {late && <p className="official-warning">마지막 발표일이 5일 이상 지났습니다. 기준일을 확인하세요.</p>}
      {data.partial && <p className="official-warning">이전 달 자료를 불러오지 못해 일부 비교값이 없습니다.</p>}
      <div className="yield-controls">
        <strong>{point.term}</strong>
        <span>{data.date} <b>{percent(point.rate)}</b></span>
        {date && <span>{date} <b>{percent(point[reference])}</b></span>}
        <div className="yield-switch" role="group" aria-label="금리 곡선 비교 시점">
          <button type="button" disabled={!data.previous_date} aria-pressed={reference === 'previous'} onClick={() => setPeriod('previous')}>직전 발표</button>
          <button type="button" disabled={!data.comparison_date} aria-pressed={reference === 'comparison'} onClick={() => setPeriod('comparison')}>20회 전</button>
        </div>
      </div>
      <CurvePlot curve={data} reference={reference} index={index} select={i => setSelection(data.points[i].term)} />
      <div className="official-scroll" tabIndex={0} role="region" aria-label="만기별 금리표">
        <table className="official-table yield-table">
          <thead><tr><th scope="col">만기</th><th scope="col">기준일</th><th scope="col">직전 발표</th><th scope="col">변화</th><th scope="col">20회 전</th></tr></thead>
          <tbody>
            {data.points.map(p => <tr key={p.term} className={selection === p.term ? 'yield-selected' : ''}>
              <th scope="row"><button type="button" aria-pressed={selection === p.term} onClick={() => setSelection(p.term)}>{p.term}</button></th>
              <td>{percent(p.rate)}</td><td>{percent(p.previous)}</td><td>{formatBp(p.change_bp)}</td><td>{percent(p.comparison)}</td>
            </tr>)}
          </tbody>
        </table>
      </div>
      <p className="official-note">
        {data.date} 미국 현지 발표 기준입니다. 만기는 순서대로 같은 간격으로 표시합니다.
        장단기 금리차가 음수이면 단기 금리가 더 높습니다. 1bp는 0.01%포인트입니다.
      </p>
    </>
  )
}

export default function TreasuryPanel() {
  const reading = useMarketResource('us-treasury', officialApi.treasury)
  return (
    <OfficialPanel<YieldCurve> reading={reading} title="미국 국채 금리" link="https://home.treasury.gov/resource-center/data-chart-center/interest-rates">
      {data => <Curve data={data} />}
    </OfficialPanel>
  )
}
