import { useEffect, useState } from 'react'
import { autotradeApi, type Bot, type EntryTimingDay, type EntryTimingLeg, type EntryTimingReport, type EntryTimingStats, type TimingGap } from '../../api/autotrade'
import './EntryTiming.css'

type BotType = Pick<Bot, 'mode' | 'kind' | 'market' | 'strategy'>
type ResultProps = { data: EntryTimingReport; enabled: boolean; names?: Record<string, string> }

export function supportsEntryTiming(bot: BotType) {
  return bot.market === 'KR' && bot.mode === 'paper'
    && (bot.kind === 'single' || bot.kind === 'multi_daytrade')
    && (bot.strategy === 'red_to_green' || bot.strategy === 'vwap_pullback')
}

const statusText: Record<EntryTimingDay['status'], string> = {
  complete: '비교 완료', collecting: '장 마감 후 계산', processing: '계산 중',
  incomplete: '자료 부족', late: '늦게 시작', no_candidates: '후보 없음',
}
const gapText: Record<TimingGap, string> = {
  calendar: '거래일 확인 필요', history: '전날 시세 부족', missing: '5분봉 누락',
  unavailable: '시세 조회 실패', invalid: '가격 또는 거래량 오류', strategy: '전략 설정 확인 필요',
  not_closed: '장 마감 전', costs: '거래 비용 확인 필요',
}

const time = (seconds: number) => new Date((seconds + 9 * 3600) * 1000).toISOString().slice(11, 16)
function rate(value: number | null, diff = false) {
  if (value == null || !Number.isFinite(value)) return '—'
  const shown = Number(value.toFixed(4))
  return `${shown > 0 ? '+' : ''}${shown.toFixed(4)}${diff ? '%p' : '%'}`
}
const tone = (v: number | null) => !v || Math.abs(v) < 0.00005 ? '' : v > 0 ? 'et-rise' : 'et-fall'

function Leg({ title, leg }: { title: string; leg: EntryTimingLeg }) {
  return (
    <div>
      <span>{title}</span>
      <strong className={tone(leg.mean_pct)}>{rate(leg.mean_pct)}</strong>
      <small>매수 {leg.trades}회 · 이익 {leg.wins}회</small>
      <small>최저 일수익률 {rate(leg.worst_pct)}</small>
    </div>
  )
}

function Results({ summary }: { summary: EntryTimingStats }) {
  const { baseline, delayed, delta_pp, included_days, early_days, no_trade_days, better_days, equal_days, worse_days } = summary
  const bothNegative = (baseline.mean_pct ?? 0) < 0 && (delayed.mean_pct ?? 0) < 0
  return (
    <>
      <div className="et-counts">
        <b>비교 {included_days}일</b> · <span title="기존 방식에서 개장 후 30분 안에 한 번이라도 매수한 날입니다.">첫 30분 매수 {early_days}일</span> · 무거래 {no_trade_days}일 포함 · 종목별 관찰 {summary.symbol_days}건
      </div>
      <div className="et-numbers" aria-label="비용을 뺀 하루 평균 수익률">
        <Leg title="기존 매수" leg={baseline} />
        <Leg title="30분 대기" leg={delayed} />
        <div>
          <span title="30분 대기의 하루 평균 수익률에서 기존 수익률을 뺀 값입니다">평균 차이</span>
          <strong className={tone(delta_pp)}>{rate(delta_pp, true)}</strong>
          <small>기존 개장 30분 내 매수</small>
          <small>{baseline.before_30}회</small>
        </div>
      </div>
      {early_days === 0 && <p className="et-caution">기존 방식이 첫 30분에 매수한 날이 없어 아직 대기 효과를 판단하기 어렵습니다.</p>}
      {early_days === 1 && <p className="et-caution">첫 30분에 매수한 날이 하루뿐입니다. 하루 결과로 매수 시각을 정하기에는 이릅니다.</p>}
      {bothNegative && <p className="et-caution">두 방식 모두 하루 평균 손실입니다. 차이는 두 결과 사이의 간격입니다.</p>}
      <div className="et-bars" aria-hidden="true">
        <i style={{ flexGrow: better_days }} /><i style={{ flexGrow: equal_days }} /><i style={{ flexGrow: worse_days }} />
      </div>
      <div className="et-counts">30분 대기 수익률이 <span className="et-rise">높은 날 {better_days}일</span> · 같은 날 {equal_days}일 · <span className="et-fall">낮은 날 {worse_days}일</span></div>
    </>
  )
}

function TradingDay({ data, names }: Pick<ResultProps, 'data' | 'names'>) {
  const [date, setDate] = useState('')
  const day = data.days.find(d => d.date === date) ?? data.days[0]
  if (!day) return null
  const { result, costs } = day
  const label = (symbol: string) => names?.[symbol] ? `${names[symbol]} (${symbol})` : symbol
  return (
    <section className="et-day" aria-label="거래일별 모의 비교">
      <div className="et-row">
        <label>거래일 <select aria-label="비교할 거래일" value={day.date} onChange={e => setDate(e.target.value)}>
          {data.days.map(d => <option key={d.date} value={d.date}>{d.date} · {statusText[d.status]}</option>)}
        </select></label>
        <span>후보 {day.expected}종목 · {time(day.observed_at)} 확인</span>
      </div>
      <p>개장 {time(day.open)} · 대기 후 매수 가능 {time(day.open + data.wait_minutes * 60)} · 청산 기준 {time(day.close - data.flatten_minutes * 60)}</p>
      {result ? (
        <p>
          기존 {rate(result.baseline.mean_pct)} ({result.baseline.trades}회) · 30분 대기 {rate(result.delayed.mean_pct)} ({result.delayed.trades}회)
          {' · '}<b className={tone(result.delta_pp)}>차이 {rate(result.delta_pp, true)}</b>
        </p>
      ) : (
        <p className="et-caution">
          {day.status === 'collecting' && '장 마감 후 같은 종목과 비용으로 두 방식을 계산합니다.'}
          {day.status === 'processing' && `계산 중 · ${day.matched}/${day.expected}종목을 확인했습니다.`}
          {day.status === 'late' && `첫 매수가 가능해진 뒤에 후보가 정해져 평균에서 제외했습니다. 개장 후 ${data.first_decision_minutes}분 전에 확인해야 합니다.`}
          {day.status === 'no_candidates' && '개장 때 비교할 후보를 찾지 못해 평균에서 제외했습니다.'}
          {day.status === 'incomplete' && `시세 확인이 끝난 종목이 ${day.matched}/${day.expected}개여서 이날 전체를 평균에서 제외했습니다.`}
        </p>
      )}
      {!!day.missing.length && <ul>{day.missing.map(({ symbol, reason }) =>
        <li key={symbol}>{label(symbol)} · {reason ? gapText[reason] : '시세 확인 미완료'}</li>)}</ul>}
      <details>
        <summary>비교 종목과 거래 비용</summary>
        {!!day.symbols.length && <p>{day.symbols.map(label).join(' · ')}</p>}
        <p>매수·매도 각각 수수료 {costs.commission_pct}%와 예상 가격 차이 {costs.slippage_pct}%, 매도 시 세금 {costs.tax_pct}%를 반영합니다.</p>
      </details>
    </section>
  )
}

export function EntryTimingResults({ data, enabled, names }: ResultProps) {
  return (
    <>
      {!enabled && <p>모의 봇이 꺼져 있어 새 거래일은 기록하지 않습니다.</p>}
      {!data.feed_configured && <p className="et-caution">국내 시장 시세 연결이 필요합니다. 가상 시세는 비교에서 제외합니다.</p>}
      {data.summary.included_days > 0 && <Results summary={data.summary} />}
      {!data.days.length && enabled && data.feed_configured && (
        <p>첫 기록을 기다립니다. 개장 후 {data.first_decision_minutes}분 전에 첫 후보가 정해지면 장 마감 후 비교합니다.</p>
      )}
      <TradingDay data={data} names={names} />
      {data.other_settings_days > 0 && <p>설정이 달랐던 {data.other_settings_days}일은 이번 집계에서 제외했습니다.</p>}
      <details className="et-help">
        <summary>비교 방법과 한계</summary>
        <ul>
          <li>정규장 개장 30분 뒤부터 새 매수만 허용합니다. 평소에는 09:30부터입니다. 지나간 신호는 다시 쓰지 않으며 매도와 손절은 계속 적용합니다.</li>
          <li>두 방식 모두 보유 없이 시작합니다. 완성된 5분봉으로 판단하고 다음 봉에서 조건이 맞으면 체결했다고 봅니다. 남은 물량은 마감 {data.flatten_minutes}분 전까지 끝난 마지막 봉의 종가로 정리합니다.</li>
          <li>첫 후보를 하루 동안 고정하고 각 종목에 같은 비중을 둡니다. 종목별 손익을 평균낸 뒤 모든 날짜에 같은 비중을 둡니다. 거래가 없으면 0%로 계산합니다.</li>
          <li>전략의 매도 조건과 공통 손절·익절·추적 손절을 반영합니다. 보유 시간별 목표 수익률, 시장 추세 필터, 계좌 잔고와 주문 한도는 비교에서 제외합니다.</li>
          <li>최근 관찰 {data.retention}일 중 같은 설정과 온전한 자료가 있는 날만 사용합니다. 거래 정지나 호가별 체결 순서에 따라 실제 성과는 달라질 수 있습니다.</li>
        </ul>
      </details>
    </>
  )
}

export default function EntryTiming({ bot }: { bot: Bot }) {
  const [data, setData] = useState<EntryTimingReport | null>(null)
  const [error, setError] = useState(false)
  const [refresh, setRefresh] = useState(0)
  const [loading, setLoading] = useState(true)
  useEffect(() => {
    const controller = new AbortController()
    let timer: number | undefined
    setLoading(true)
    autotradeApi.entryComparison(bot.id, controller.signal).then(report => {
      if (controller.signal.aborted) return
      setData(report)
      setError(false)
      const day = report.days[0]
      if (bot.enabled && day && (day.status === 'processing' || day.status === 'collecting')) {
        const delay = Math.max(30_000, (day.close + 120) * 1000 - Date.now())
        timer = window.setTimeout(() => setRefresh(r => r + 1), delay)
      }
    }).catch(() => {
      if (!controller.signal.aborted) {
        setData(null)
        setError(true)
      }
    }).finally(() => { if (!controller.signal.aborted) setLoading(false) })
    return () => {
      controller.abort()
      window.clearTimeout(timer)
    }
  }, [bot.id, bot.enabled, bot.updated_at, refresh])

  return (
    <section className="et-panel" aria-label="매수 시각 모의 비교" aria-busy={loading}>
      <div className="et-row">
        <h4>개장 30분 뒤에 사면 어땠을까?</h4>
        <span className="et-tag">모의 비교</span>
        <button type="button" className="small" disabled={loading} onClick={() => setRefresh(r => r + 1)}>다시 확인</button>
      </div>
      <p>비용을 뺀 하루 평균 수익률을 비교합니다. 봇의 주문 시간은 그대로입니다.</p>
      {error && <p role="alert">비교 기록을 불러오지 못했습니다. 잠시 후 다시 확인해 주세요.</p>}
      {loading && !data && <p role="status">비교 기록을 불러오는 중입니다.</p>}
      {data && <EntryTimingResults data={data} enabled={bot.enabled} names={bot.symbol_names} />}
    </section>
  )
}
