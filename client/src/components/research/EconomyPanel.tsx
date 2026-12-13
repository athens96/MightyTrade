import { useState } from 'react'
import { economicIds, officialApi, type EconomicId, type EconomicSeries } from '../../api/official'
import { useMarketResource } from '../../hooks/useMarketResource'
import { OfficialPanel } from './OfficialPanels'

const payroll = 'CES0000000001'
const unemployment = 'LNS14000000'
const indicators: Record<EconomicId, { title: string; unit: string; description: string }> = {
  CUUR0000SA0: {
    title: '소비자물가', unit: '전년 동월 대비',
    description: '미국 도시 소비자의 상품·서비스 가격 지수(CPI-U)를 1년 전 같은 달과 비교합니다. 계절조정 전 지수를 사용합니다.',
  },
  CUUR0000SA0L1E: {
    title: '근원 소비자물가', unit: '전년 동월 대비',
    description: '식품과 에너지를 제외한 소비자물가입니다. 계절조정 전 지수를 1년 전 같은 달과 비교합니다.',
  },
  LNS14000000: {
    title: '실업률', unit: '계절조정',
    description: '일하는 사람과 일자리를 구하는 실업자를 합한 경제활동인구에서 실업자가 차지하는 비율입니다.',
  },
  CES0000000001: {
    title: '비농업 고용 증감', unit: '전월 대비',
    description: '농업 등을 제외한 사업체의 일자리 수가 한 달 동안 얼마나 늘거나 줄었는지 나타냅니다. 계절조정 수치입니다.',
  },
}

function display(id: EconomicId, value?: number | null) {
  if (value == null) return '—'
  if (id === payroll) return (value > 0 ? '+' : '') + value.toLocaleString('ko-KR') + '개'
  return Number(value.toFixed(1)).toFixed(1) + '%'
}

function original(id: EconomicId, value: number | null) {
  if (value == null) return '—'
  if (id === payroll) return (value * 1000).toLocaleString('ko-KR') + '개'
  if (id === unemployment) return display(id, value)
  return value.toFixed(3)
}

function History({ series: { id, months } }: { series: EconomicSeries }) {
  const [index, setIndex] = useState(months.length - 1)
  const current = months[index]
  const { title, description } = indicators[id]
  const numbers = months.flatMap(p => p.value == null ? [] : [p.value])
  const bars = id === payroll
  const min = numbers.length ? Math.min(...numbers) : 0
  const max = numbers.length ? Math.max(...numbers) : 0
  const pad = Math.max(bars ? 1 : .1, (max - min) * .1)
  const low = (bars ? Math.min(0, min) : min) - pad
  const high = (bars ? Math.max(0, max) : max) + pad
  const x = (i: number) => (i + .5) * 600 / months.length
  const y = (n: number) => 12 + (high - n) * 108 / (high - low)
  const line = months.map((p, i) => p.value == null ? '' :
    `${months[i - 1]?.value == null ? 'M' : 'L'}${x(i)} ${y(p.value)}`).join(' ')
  const latest = months[months.length - 1]
  const delayed = Date.now() - Date.parse(latest.month + '-01') > 90 * 86400000
  return (
    <>
      <div className="economy-caption">
        <b>{title} · {current.month}</b>
        <span>{display(id, current.value)}{current.preliminary && ' · 잠정'}</span>
        {id !== unemployment && <small>{bars ? '일자리 수' : '지수'} {original(id, current.raw)}</small>}
        <a href={`https://data.bls.gov/timeseries/${id}`} target="_blank" rel="noopener noreferrer">통계 원문 ↗</a>
      </div>
      {delayed && <p className="official-warning">가장 최근 기준월이 {latest.month}입니다. 새 발표가 있는지 원문을 확인하세요.</p>}
      {numbers.length ? <div className="economy-chart">
        <div className="economy-scale" aria-hidden="true">
          <small style={{ top: y(max) / 1.32 + '%' }}>{display(id, max)}</small>
          {min !== max && y(min) - y(max) > 23 && <small style={{ top: y(min) / 1.32 + '%' }}>{display(id, min)}</small>}
        </div>
        <svg role="img" aria-label={`${title} 최근 13개월. 아래에서 월별 값을 확인하세요.`} viewBox="0 0 600 132"
          onPointerMove={e => {
            const b = e.currentTarget.getBoundingClientRect()
            setIndex(Math.max(0, Math.min(months.length - 1, Math.floor((e.clientX - b.left) / b.width * months.length))))
          }}>
          {[12, 66, 120].map(level => <line key={level} x1="0" y1={level} x2="600" y2={level} stroke="#293443" />)}
          {low < 0 && high > 0 && <line x1="0" y1={y(0)} x2="600" y2={y(0)} stroke="#8390a4" />}
          <line x1={x(index)} y1="3" x2={x(index)} y2="129" stroke="#99abbe" strokeDasharray="4 3" />
          {!bars && <path d={line} stroke="#61dfcc" fill="none" strokeWidth="2.6" strokeLinejoin="round" />}
          {months.map((p,i) => {
            if (p.value == null) return <text key={p.month} x={x(i)} y="124" fill="#afbdcf" fontSize="16" textAnchor="middle">—</text>
            const cy = y(p.value)
            if (bars) return <rect key={p.month} x={x(i)-12} y={Math.min(cy, y(0))} width="24"
              height={Math.max(1, Math.abs(cy-y(0)))} rx="2" fill={p.value >= 0 ? '#63ddce' : '#8aaff7'} opacity={index === i ? 1 : .72} />
            return <circle key={p.month} cx={x(i)} cy={cy} r={index === i ? 5 : 3} fill={index === i ? '#fff' : '#63ddce'} />
          })}
        </svg>
        <input type="range" min={0} max={months.length - 1} step={1} value={index}
          aria-label={title + ' 기준월'} aria-valuetext={current.month + ' ' + display(id, current.value)}
          onChange={e => setIndex(Number(e.target.value))} />
        <div className="economy-dates"><small>{months[0].month}</small><small>13개월 · 월별 값</small><small>{latest.month}</small></div>
      </div> : <p className="official-note">비교할 수 있는 월별 자료가 없습니다.</p>}
      {(current.value === null || current.noted) && <p className="official-warning">
        {current.value === null ? '해당 월이나 비교할 달의 값이 없어 계산을 비웠습니다.' : '이 수치에 통계 주석이 있습니다. 원문을 함께 확인하세요.'}
      </p>}
      <p className="official-note">{description} {months.some(p => p.preliminary) && '잠정치는 다음 발표에서 바뀔 수 있습니다.'}</p>
      <details className="desk-help">
        <summary>월별 수치와 원자료 보기</summary>
        <div className="official-scroll">
          <table className="official-table">
            <thead><tr><th>기준월</th><th>{indicators[id].unit}</th>{id !== unemployment && <th>{bars ? '일자리 수' : '지수'}</th>}<th>비고</th></tr></thead>
            <tbody>{[...months].reverse().map(p => <tr key={p.month}>
              <th>{p.month}</th><td>{display(id, p.value)}</td>{id !== unemployment && <td>{original(id, p.raw)}</td>}
              <td>{p.preliminary ? '잠정' : p.value == null ? '자료 없음' : p.noted ? '주석' : ''}</td>
            </tr>)}</tbody>
          </table>
        </div>
      </details>
    </>
  )
}
function Indicators({ series }: { series: EconomicSeries[] }) {
  const [choice, setChoice] = useState<EconomicId>(series[0].id)
  const selected = series.find(s => s.id === choice) ?? series[0]
  return (
    <>
      <div className="economic-indicators" role="group" aria-label="미국 경제 지표 선택">
        {economicIds.map(id => {
          const item = series.find(s => s.id === id)
          const latest = item?.months.at(-1)
          const previous = item?.months.at(-2)
          return <button key={id} type="button" aria-pressed={selected.id === id} disabled={!item} onClick={() => setChoice(id)}>
            <span>{indicators[id].title}</span>
            <small>{indicators[id].unit}</small>
            <b>{display(id, latest?.value)}</b>
            <small>{latest ? latest.month + (latest.preliminary ? ' · 잠정' : '') : '조회 실패'}</small>
            <small>직전 달 {display(id, previous?.value)}</small>
          </button>
        })}
      </div>
      <History series={selected} key={selected.id + selected.months.at(-1)?.month} />
    </>
  )
}

export default function EconomyPanel() {
  const reading = useMarketResource('us-economy', officialApi.economy)
  return (
    <div className="economy-panel">
      <OfficialPanel reading={reading} title="미국 물가와 고용" link="https://www.bls.gov/">
        {data => <Indicators series={data.series} />}
      </OfficialPanel>
      <div className="economy-links">
        <small>통계는 기준월별로 표시합니다. 새 자료 확인 간격은 2시간입니다.</small>
        <a href="https://www.bls.gov/schedule/news_release/cpi.htm" target="_blank" rel="noopener noreferrer">물가 발표 일정 ↗</a>
        <a href="https://www.bls.gov/schedule/news_release/empsit.htm" target="_blank" rel="noopener noreferrer">고용 발표 일정 ↗</a>
      </div>
    </div>
  )
}
