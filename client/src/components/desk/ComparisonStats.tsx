import type { Comparison } from '../../lib/deskAnalytics'
import { MIN_DAILY_SAMPLES } from '../../lib/deskAnalytics'
import { direction, signed } from '../../lib/marketDesk'
import { palette } from './TrendChart'

function format(value: number | null, unit = '') {
  return value === null || !Number.isFinite(value) ? '—' : value.toFixed(2) + unit
}

export default function ComparisonStats({ result }: { result: Comparison }) {
  const { samples, lines, correlations } = result
  const first = lines[0].symbol
  return (
    <section className="desk-card comparison-stats">
      <h3>수익과 위험 <small>기준 {first}</small></h3>
      <div className="desk-scroll" tabIndex={0} role="region" aria-label="비교 지표 표">
        <table>
          <thead><tr>
            <th>종목</th>
            <th title="첫날 종가와 마지막 종가의 차이입니다.">기간 수익률</th>
            <th title="기간 중 종가가 앞선 고점에서 가장 깊게 떨어진 폭입니다.">최대 낙폭</th>
            <th title="하루 수익률의 표본 표준편차를 연간 252일 기준으로 환산합니다.">연 변동성</th>
            <th title="기준 종목과 하루 등락률이 얼마나 비슷하게 움직였는지 보여줍니다.">상관계수</th>
            <th title="기준 종목의 하루 수익률이 1%p 변할 때 이 종목이 함께 움직인 정도입니다.">베타</th>
          </tr></thead>
          <tbody>{lines.map((l, i) => {
            const ret = l.returns.at(-1) ?? null
            return <tr key={l.symbol}>
              <th scope="row" style={{ color: palette[i] }}>{l.symbol}</th>
              <td className={direction(ret)}>{signed(ret)}</td>
              <td className={direction(l.mdd)}>{signed(l.mdd)}</td>
              <td>{format(l.volatility, '%')}</td>
              <td>{format(l.correlation)}</td>
              <td>{format(l.beta)}</td>
            </tr>
          })}</tbody>
        </table>
      </div>
      {samples >= MIN_DAILY_SAMPLES && lines.length > 1 && <>
        <h3>함께 움직인 정도</h3>
        <div className="desk-scroll" tabIndex={0} role="region" aria-label="종목별 수익률 상관계수">
          <table className="correlation-grid">
            <thead><tr><th>상관계수</th>{lines.map((l, i) => <th key={l.symbol} style={{ color: palette[i] }}>{l.symbol}</th>)}</tr></thead>
            <tbody>{correlations.map((row, i) => <tr key={lines[i].symbol}>
              <th scope="row" style={{ color: palette[i] }}>{lines[i].symbol}</th>
              {row.map((value, j) => {
                const color = value != null && value < 0 ? '143, 107, 236' : '41, 178, 166'
                return <td key={lines[j].symbol} style={{
                  background: value == null || i === j ? undefined : `rgba(${color}, ${Math.abs(value) * 0.43})`,
                }}>{format(value)}</td>
              })}
            </tr>)}</tbody>
          </table>
        </div>
        <p className="desk-note">+1에 가까우면 같은 방향으로, −1에 가까우면 반대 방향으로 움직였습니다. 0은 뚜렷한 직선 관계가 없다는 뜻입니다.</p>
      </>}
      <details className="desk-help">
        <summary>계산 기준과 읽는 법</summary>
        <p>기간 수익률과 최대 낙폭은 함께 가격이 있는 날의 종가를 씁니다. 기간 중 이전 최고 종가보다 가장 크게 하락한 비율이 최대 낙폭입니다.</p>
        <p>연 변동성은 일간 등락률의 표본 표준편차에 √252를 곱한 값입니다. 상관계수는 두 종목의 일간 등락률을 비교합니다. 베타는 {first}와의 공분산을 {first}의 분산으로 나눈 값입니다.</p>
        <p>공통 일간 수익률이 {MIN_DAILY_SAMPLES}개 미만이면 세 통계를 생략합니다. 분모가 0인 값은 계산할 수 없습니다. 기록이 모두 빠진 거래일은 구분할 수 없습니다.</p>
      </details>
    </section>
  )
}
