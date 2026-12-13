import { useEffect, useRef, useState } from 'react'
import { researchTime } from '../../lib/researchHub'
import { aiApi, type CommitteeOrderContext, type CommitteeReport } from '../../api/ai'
import type { Market } from '../../api/types'

interface Props {
  market: Market
  symbol: string
  orderContext?: CommitteeOrderContext
  compact?: boolean
  autoRun?: boolean
}

const STANCE_LABEL: Record<string, string> = {
  bullish: '긍정',
  neutral: '중립',
  cautious: '신중',
  bearish: '경고',
}

const STANCE_TONE: Record<string, string> = {
  bullish: 'up',
  neutral: 'muted',
  cautious: 'warn',
  bearish: 'down',
}

const VERDICT_STYLE: Record<string, { border: string; badge: string }> = {
  BUY: { border: '#2ea043', badge: 'pass' },
  HOLD: { border: '#388bfd', badge: 'warn' },
  CAUTION: { border: '#d29922', badge: 'warn' },
  AVOID: { border: '#f85149', badge: 'fail' },
}

export default function CommitteePanel(props: Props) {
  const { market, symbol, orderContext } = props
  return <StockCheck key={JSON.stringify([market, symbol, orderContext])} {...props} />
}

function StockCheck({ market, symbol, orderContext, compact = false, autoRun = false }: Props) {
  const [report, setReport] = useState<CommitteeReport | null>(null)
  const [loading, setLoading] = useState(false)
  const [error, setError] = useState('')
  const autoStarted = useRef(false)

  const run = async (forceRefresh = false) => {
    setLoading(true)
    setError('')
    try {
      const r = await aiApi.diagnose({
        market,
        symbol,
        force_refresh: forceRefresh,
        order_context: orderContext,
      })
      if (r.engine !== 'quant_committee' || r.market !== market || r.symbol !== symbol.trim().toUpperCase()) {
        throw new Error('선택한 종목의 무료 진단 결과를 확인할 수 없습니다.')
      }
      setReport(r)
    } catch (e) {
      setError((e as Error).message || '종목을 진단하지 못했습니다.')
    } finally {
      setLoading(false)
    }
  }

  useEffect(() => {
    if (autoRun && !autoStarted.current) {
      autoStarted.current = true
      void run()
    }
  }, [autoRun])

  const vStyle = VERDICT_STYLE[report?.verdict ?? 'HOLD'] ?? VERDICT_STYLE.HOLD

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: compact ? 8 : 10 }}>
      <div style={{ display: 'flex', flexWrap: 'wrap', alignItems: 'center', gap: 6 }}>
        <button
          type="button"
          className="primary small"
          disabled={loading}
          title="주가 흐름, 재무, 뉴스와 시장 상황, 위험을 정해진 기준으로 계산합니다."
          onClick={() => void run(false)}
        >
          {loading ? '계산 중…' : report ? '다시 진단' : '무료 종목 진단'}
        </button>
        {report && (
          <button
            type="button"
            className="small"
            disabled={loading}
            title="15분 동안 저장한 결과를 쓰지 않고 다시 계산합니다."
            onClick={() => void run(true)}
          >
            ↻ 새로고침
          </button>
        )}
      </div>

      {!report && !loading && !error && (
        <div
          className="research-card"
          style={{ padding: compact ? '8px 10px' : '10px 12px' }}
        >
          <p className="small" style={{ margin: '0 0 6px' }}>
            <b>주가 흐름, 재무, 뉴스와 시장 상황, 위험</b>을 점검하고 긍정적인 점과 주의할 점을 함께 보여 줍니다.
          </p>
          <p className="muted small" style={{ margin: 0 }}>
            외부 AI 키 없이 마이티 트레이드에서 계산합니다. 진단을 눌러도 주문은 전송되지 않습니다.
          </p>
        </div>
      )}

      {error && <p className="error small" style={{ margin: 0 }}>{error}</p>}

      {report && (
        <>
          <div
            className="research-card"
            style={{
              borderLeft: `3px solid ${vStyle.border}`,
              padding: compact ? '8px 10px' : '10px 12px',
            }}
          >
            <div style={{ display: 'flex', flexWrap: 'wrap', alignItems: 'center', gap: 6, marginBottom: 4 }}>
              <span className={`risk-audit-badge ${vStyle.badge}`}>
                종합 의견 · {report.verdict_label}
              </span>
              {report.score != null && (
                <span className="small" title="주가 흐름 30%, 재무 25%, 뉴스와 시장 상황 20%, 위험 관리 25%를 반영합니다. 수익 확률을 뜻하지 않습니다.">
                  종합 <b>{report.score}점</b>
                </span>
              )}
              <span className="muted small" style={{ marginLeft: 'auto' }}>
                {report.simulated ? '모의 자료' : '자체 계산'} · {researchTime(report.generated_at)}
                {report.cached ? ' · 이전 결과' : ''}
              </span>
            </div>
            <p className="small" style={{ margin: '4px 0' }}>
              <b>{report.headline_ko}</b>
            </p>
            <p className="small" style={{ margin: '4px 0' }}>{report.summary_ko}</p>
            {report.action_plan_ko && (
              <p className="small muted" style={{ margin: '4px 0' }}>
                <b>참고 사항</b> {report.action_plan_ko}
              </p>
            )}
            {report.watch_points?.length > 0 && (
              <div className="small muted" style={{ marginTop: 4 }}>
                <b>확인할 내용</b> {report.watch_points.join(' · ')}
              </div>
            )}
          </div>

          <div
            style={{
              display: 'grid',
              gridTemplateColumns: compact ? '1fr' : 'repeat(auto-fit, minmax(220px, 1fr))',
              gap: 8,
            }}
          >
            {report.analysts.map((a) => (
              <div
                key={a.role}
                className="research-card"
                style={{ padding: '8px 10px', margin: 0 }}
              >
                <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', gap: 6, marginBottom: 4 }}>
                  <b className="small">{a.title}</b>
                  <span className={`small ${STANCE_TONE[a.stance] ?? ''}`}>
                    <b>{STANCE_LABEL[a.stance] ?? a.stance}</b> · {a.score}점
                  </span>
                </div>
                <p className="small muted" style={{ margin: 0 }}>{a.summary}</p>
              </div>
            ))}
          </div>

          <div
            style={{
              display: 'grid',
              gridTemplateColumns: compact ? '1fr' : '1fr 1fr',
              gap: 8,
            }}
          >
            <div className="research-card" style={{ borderLeft: '3px solid #2ea043', padding: '8px 10px', margin: 0 }}>
              <b className="small up">{report.debate.bull?.title || '긍정적으로 볼 점'}</b>
              <ul className="small" style={{ margin: '4px 0 0', paddingLeft: 16 }}>
                {(report.debate.bull?.points ?? []).map((p, idx) => (
                  <li key={idx}>{p}</li>
                ))}
              </ul>
            </div>
            <div className="research-card" style={{ borderLeft: '3px solid #f85149', padding: '8px 10px', margin: 0 }}>
              <b className="small down">{report.debate.bear?.title || '주의할 점'}</b>
              <ul className="small" style={{ margin: '4px 0 0', paddingLeft: 16 }}>
                {(report.debate.bear?.points ?? []).map((p, idx) => (
                  <li key={idx}>{p}</li>
                ))}
              </ul>
            </div>
          </div>

          <p className="muted small" style={{ margin: 0, fontSize: 11 }}>
            {report.safety_notice}
          </p>
        </>
      )}
    </div>
  )
}
