import { useEffect, useId, useRef, useState, type KeyboardEvent, type PointerEvent } from 'react'
import type { Market } from '../../api/types'
import { dateLabel, type Comparison, type PriceLine } from '../../lib/deskAnalytics'
import { signed } from '../../lib/marketDesk'
import { priceFormatter } from '../chart/format'

export const palette = ['#50dbcc', '#f9bf61', '#b9a0ff', '#7caaff', '#ee8fa7']
export type ChartMode = 'prices' | 'returns' | 'drawdowns'

function yScale(min: number, max: number, positive: boolean) {
  const range = max - min || Math.max(0.04, Math.abs(max) * 0.01)
  const scale = 10 ** Math.floor(Math.log10(range / 4))
  const step = ([1, 2, 2.5, 5, 10].find(n => n * scale >= range / 4) ?? 10) * scale
  const lower = Math.floor((min - range * 0.04) / step) * step
  const low = positive ? Math.max(0, lower) : lower
  const high = max === 0 && min < 0 ? 0 : Math.ceil((max + range * 0.04) / step) * step
  const ticks = Array.from({ length: Math.round((high - low) / step) + 1 }, (_, i) => low + step * i)
  return { ticks, low, high, step }
}

function selectedValue(line: PriceLine, mode: ChartMode, index: number, fmt: (v: number) => string) {
  const price = fmt(line.prices[index])
  return mode === 'prices' ? `${price} · ${signed(line.returns[index])}` : `${signed(line[mode][index])} · ${price}`
}

export default function TrendChart({ result, market, mode, marker, news = [], selectNews }: {
  result: Comparison
  market: Market
  mode: ChartMode
  marker?: number
  news?: number[]
  selectNews?: (index: number) => void
}) {
  const { lines, times } = result
  const [focus, setFocus] = useState<number | null>(null)
  useEffect(() => { setFocus(null) }, [marker])
  const svg = useRef<SVGSVGElement>(null)
  const [width, setWidth] = useState(680)
  const fillId = useId()
  useEffect(() => {
    if (!svg.current) return
    const observer = new ResizeObserver(entries => {
      const w = entries[0]?.contentRect.width
      if (w > 0) setWidth(Math.max(200, Math.floor(w)))
    })
    observer.observe(svg.current)
    return () => observer.disconnect()
  }, [])
  const fmt = priceFormatter(market)
  const isPrice = mode === 'prices'
  const all = lines.flatMap(l => l[mode])
  const { ticks, low, high, step } = yScale(Math.min(...all), Math.max(...all), isPrice)
  const digits = Number.isInteger(step) ? 0 : Number.isInteger(step * 10) ? 1 : 2
  const labels = ticks.map(t => isPrice ? fmt(t) : signed(t, '%', digits))
  const left = Math.min(width * 0.37, Math.max(...labels.map(l => l.length)) * 7 + 14)
  const right = width - 12
  const top = news.length ? 24 : 14
  const bottom = width >= 640 ? 236 : 193
  const height = bottom + 32
  const end = times.length - 1
  const index = Math.min(end, focus ?? marker ?? end)
  const x = (i: number) => left + i / end * (right - left)
  const y = (price: number) => top + (high - price) / (high - low) * (bottom - top)
  const linePath = (data: number[]) => data.map((v, i) => `${i === 0 ? 'M' : 'L'}${x(i).toFixed(2)},${y(v).toFixed(2)}`).join(' ')
  const count = Math.max(1, Math.min(end, Math.floor((right - left) / 92)))
  const move = (event: PointerEvent<SVGSVGElement>) => {
    const bounds = event.currentTarget.getBoundingClientRect()
    const px = (event.clientX - bounds.left) / bounds.width * width
    setFocus(Math.max(0, Math.min(end, Math.round((px - left) / (right - left) * end))))
  }
  const navigate = (event: KeyboardEvent<SVGSVGElement>) => {
    if ((event.key === 'Enter' || event.key === ' ') && news.includes(index) && selectNews) {
      event.preventDefault()
      if (!event.repeat) selectNews(index)
      return
    }
    const target = { Home: 0, End: end, ArrowLeft: index - 1, ArrowRight: index + 1, ArrowDown: index - 1, ArrowUp: index + 1 }[event.key]
    if (target === undefined) return
    event.preventDefault()
    setFocus(Math.max(0, Math.min(end, target)))
  }
  const date = dateLabel(times[index])
  const description = lines.map(line => `${line.symbol} ${selectedValue(line, mode, index, fmt)}`).join(', ')

  return (
    <div className="trend-chart">
      <div className="trend-legend">
        <time dateTime={date}>{date}</time>
        {lines.map((line, i) => <span key={line.symbol}>
          <b style={{ color: palette[i] }}>{line.symbol}</b>
          {selectedValue(line, mode, index, fmt)}
        </span>)}
      </div>
      <svg ref={svg} viewBox={`0 0 ${width} ${height}`} height={height} width="100%"
        role="slider" tabIndex={0} aria-label="일봉 날짜 선택" aria-valuemin={0} aria-valuemax={end}
        aria-valuenow={index} aria-valuetext={`${date} · ${description}${news.includes(index) ? ' · Enter로 기사 선택' : ''}`} onKeyDown={navigate}
        onPointerMove={move} onPointerDown={move} onPointerLeave={e => { if (e.pointerType === 'mouse') setFocus(null) }}>
        <defs>
          <linearGradient id={fillId} x1="0" x2="0" y1="0" y2="1">
            <stop offset="0%" stopColor={palette[0]} stopOpacity=".22" />
            <stop offset="100%" stopColor={palette[0]} stopOpacity=".01" />
          </linearGradient>
        </defs>
        {ticks.map((value, i) => <g key={i}>
          <line x1={left} x2={right} y1={y(value)} y2={y(value)} stroke={Math.abs(value) < step * 1e-5 ? '#536075' : '#243040'} />
          <text x={left - 9} y={y(value) + 4} textAnchor="end">{labels[i]}</text>
        </g>)}
        {Array.from({ length: count + 1 }, (_, n) => {
          const i = Math.round(n / count * end)
          return <g key={i}>
            <line x1={x(i)} x2={x(i)} y1={top} y2={bottom} stroke="#263242" strokeDasharray="2 6" />
            <text x={x(i)} y={bottom + 21} textAnchor={n === count ? 'end' : n === 0 ? 'start' : 'middle'}>{dateLabel(times[i]).slice(2).replaceAll('-', '.')}</text>
          </g>
        })}
        {lines.length === 1 && <path d={`${linePath(lines[0][mode])} L${right},${bottom} L${left},${bottom} Z`} fill={`url(#${fillId})`} />}
        {lines.map((l, i) => <path key={l.symbol} stroke={palette[i]} strokeWidth={i ? 1.75 : 2.3}
          strokeLinejoin="round" fill="none" d={linePath(l[mode])} />)}
        {marker != null && marker >= 0 && marker <= end && <g aria-hidden>
          <line x1={x(marker)} x2={x(marker)} y1={top} y2={bottom} stroke="#ffc36a" strokeWidth="2" />
          <path d={`M${x(marker) - 5} ${top - 6}h10l-5 8Z`} fill="#ffc36a" />
        </g>}
        <line x1={x(index)} x2={x(index)} y1={top} y2={bottom} stroke="#9bafc1" strokeDasharray="3 3" />
        {lines.map((l, i) => <circle key={l.symbol} cx={x(index)} cy={y(l[mode][index])} fill={palette[i]} r={4} stroke="#111923" strokeWidth="1.5" />)}
        {news.map((i, n) => {
          const start = Math.max(x(i) - 12, n > 0 ? (x(i) + x(news[n - 1])) / 2 : 0)
          const finish = Math.min(x(i) + 12, n + 1 < news.length ? (x(i) + x(news[n + 1])) / 2 : width)
          return <g key={i} aria-hidden className="article-mark" onClick={() => selectNews?.(i)}>
            <title>{dateLabel(times[i])} 일봉과 연결된 기사 보기</title>
            <circle cx={x(i)} cy={10} r={i === marker ? 4.5 : 3} fill="#ffc36a" />
            <rect x={start} y={0} width={finish - start} height={top} fill="transparent" />
          </g>
        })}
      </svg>
    </div>
  )
}
