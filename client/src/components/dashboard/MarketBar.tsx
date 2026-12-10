import type { MarketRegime, SessionStatus } from '../../api/market'
import { useMarketData } from '../../context/MarketDataContext'
import { formatUsScheduleTooltip } from '../../lib/usMarketHours'

const time = (iso?: string) => (iso ? new Date(iso).toLocaleTimeString('ko-KR', { hour: '2-digit', minute: '2-digit', hourCycle: 'h23' }) : '')
const fmtSec = (ts: number | null) =>
  ts ? new Date(ts).toLocaleTimeString('ko-KR', { hour: '2-digit', minute: '2-digit', second: '2-digit', hour12: false }) : ''

function Status({ name, s, extraTip }: { name: string; s: SessionStatus; extraTip?: string }) {
  const baseTip = s.open ? `${time(s.until)}까지` : s.next ? `다음: ${s.next.label} ${new Date(s.next.at).toLocaleString('ko-KR')}` : ''
  const tip = extraTip ? (baseTip ? `${baseTip}\n\n${extraTip}` : extraTip) : baseTip
  return (
    <span className="mb-status" title={tip}>
      <i className={`dot ${s.open ? 'on' : ''}`} aria-hidden />
      {name} <b>{s.label}</b>
      <span className="muted">{s.open ? ` ~${time(s.until)}` : s.next ? ` · ${s.next.label} ${time(s.next.at)}` : ''}</span>
    </span>
  )
}

function RegimePill({ r }: { r?: MarketRegime }) {
  if (!r) return null
  const tip = `${r.benchmark_name ?? r.benchmark} 종가 ${r.close ?? '-'} · ${r.ma_short}일선 ${r.ma_short_val ?? '-'} / ${r.ma_long}일선 ${r.ma_long_val ?? '-'}`
  return (
    <span className="mb-status" title={tip}>
      <span className="muted">{r.market === 'KR' ? '국내온도' : '미국온도'}</span> <b>{r.label}</b>
    </span>
  )
}

/** KOSPI / KOSDAQ, Market Timing traffic lights, and KR / US session status (pre-warmed globally). */
export default function MarketBar() {
  const { overview: data, overviewAt, regimes } = useMarketData()
  if (!data && !regimes) return null
  const updatedNote = overviewAt ? `최근 갱신: ${fmtSec(overviewAt)} (다른 탭에 있어도 백그라운드에서 적정 주기로 자동 갱신)` : ''
  return (
    <div className="market-bar">
      {data?.indices.map((i) => (
        <span key={i.symbol} className="mb-index" title={updatedNote || undefined}>
          <span className="muted">{i.symbol}</span>{' '}
          <b>{i.price.toLocaleString(undefined, { minimumFractionDigits: 2, maximumFractionDigits: 2 })}</b>{' '}
          <span className={i.change > 0 ? 'up' : i.change < 0 ? 'down' : 'muted'}>
            {i.change > 0 ? '+' : ''}
            {i.change.toFixed(2)} ({i.change > 0 ? '+' : ''}
            {i.change_pct.toFixed(2)}%)
          </span>
        </span>
      ))}
      <RegimePill r={regimes?.KR} />
      <RegimePill r={regimes?.US} />
      <div className="spacer" />
      {data && <Status name="국내" s={data.status.KR} />}
      {data && <Status name="미국" s={data.status.US} extraTip={formatUsScheduleTooltip()} />}
    </div>
  )
}
