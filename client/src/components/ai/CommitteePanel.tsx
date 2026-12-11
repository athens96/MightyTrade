import { useEffect, useRef, useState } from 'react'
import { Link } from 'react-router-dom'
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

export default function CommitteePanel({ market, symbol, orderContext, compact = false, autoRun = false }: Props) {
  const [report, setReport] = useState<CommitteeReport | null>(null)
  const [loading, setLoading] = useState(false)
  const [error, setError] = useState('')
  const [forceQuant, setForceQuant] = useState(false)
  const keyRef = useRef(`${market}:${symbol}`)

  const run = async (forceRefresh = false) => {
    setLoading(true)
    setError('')
    try {
      const r = await aiApi.diagnose({
        market,
        symbol,
        mode: forceQuant ? 'quant' : 'auto',
        force_refresh: forceRefresh,
        order_context: orderContext,
      })
      setReport(r)
    } catch (e) {
      setError((e as Error).message || 'AI 투자위원회 진단에 실패했습니다.')
    } finally {
      setLoading(false)
    }
  }

  useEffect(() => {
    const nextKey = `${market}:${symbol}`
    if (keyRef.current !== nextKey) {
      keyRef.current = nextKey
      setReport(null)
      setError('')
    }
    if (autoRun) {
      void run(false)
    }
  }, [market, symbol, autoRun])

  const vStyle = VERDICT_STYLE[report?.verdict ?? 'HOLD'] ?? VERDICT_STYLE.HOLD

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: compact ? 8 : 10 }}>
      <div style={{ display: 'flex', flexWrap: 'wrap', alignItems: 'center', gap: 6 }}>
        <button
          type="button"
          className="primary small"
          disabled={loading}
          title="기술적·재무·뉴스/거시·리스크 4개 관점 분석가와 강세/약세 찬반 토론을 실행해 종합 진단 리포트를 받습니다"
          onClick={() => void run(false)}
        >
          {loading ? '🏛️ 위원회 토론 중…' : report ? '🏛️ 다시 진단' : '🏛️ AI 투자위원회 소집'}
        </button>
        {report && (
          <button
            type="button"
            className="small"
            disabled={loading}
            title="15분 캐시를 무시하고 최신 시세·뉴스로 위원회를 새로 소집합니다"
            onClick={() => void run(true)}
          >
            ↻ 새로고침
          </button>
        )}
        <label
          className="check small"
          style={{ marginLeft: 'auto' }}
          title="켜면 내 LLM API 키를 호출하지 않고 무료 퀀트 규칙 엔진만으로 즉시 분석합니다"
        >
          <input
            type="checkbox"
            checked={forceQuant}
            onChange={(e) => setForceQuant(e.target.checked)}
          />
          <span>무료 퀀트 엔진만</span>
        </label>
      </div>

      {!report && !loading && !error && (
        <div
          className="research-card"
          style={{ padding: compact ? '8px 10px' : '10px 12px' }}
        >
          <p className="small" style={{ margin: '0 0 6px' }}>
            <b>4명의 전문 분석가(기술적 · 재무 · 뉴스/거시 · 리스크)</b>가 데이터를 점검하고,
            <b>강세론 vs 약세론 찬반 토론</b>을 거쳐 최종 의견을 정리해 드립니다.
          </p>
          <p className="muted small" style={{ margin: 0 }}>
            API 키가 없어도 무료 퀀트 엔진으로 즉시 동작합니다. 심층 AI 토론을 쓰려면{' '}
            <Link to="/settings">설정 → AI 투자위원회 API 키</Link>에서 OpenAI·Claude·Gemini 키를 등록하세요.
          </p>
        </div>
      )}

      {error && <p className="error small" style={{ margin: 0 }}>{error}</p>}

      {report && (
        <>
          {/* Final Chair Verdict */}
          <div
            className="research-card"
            style={{
              borderLeft: `3px solid ${vStyle.border}`,
              padding: compact ? '8px 10px' : '10px 12px',
            }}
          >
            <div style={{ display: 'flex', flexWrap: 'wrap', alignItems: 'center', gap: 6, marginBottom: 4 }}>
              <span className={`risk-audit-badge ${vStyle.badge}`}>
                최종 판정 · {report.verdict_label}
              </span>
              <span className="small">
                확신도 <b>{report.confidence_pct}%</b>
              </span>
              <span className="muted small" style={{ marginLeft: 'auto' }}>
                {report.engine.startsWith('llm:') ? `🤖 ${report.engine_label}` : '📐 퀀트 기본 엔진'}
                {report.cached ? ' · 캐시' : ''}
              </span>
            </div>
            <p className="small" style={{ margin: '4px 0' }}>
              <b>{report.headline_ko}</b>
            </p>
            <p className="small" style={{ margin: '4px 0' }}>{report.summary_ko}</p>
            {report.action_plan_ko && (
              <p className="small muted" style={{ margin: '4px 0' }}>
                <b>실전 제안:</b> {report.action_plan_ko}
              </p>
            )}
            {report.watch_points?.length > 0 && (
              <div className="small muted" style={{ marginTop: 4 }}>
                <b>핵심 관찰 포인트:</b> {report.watch_points.join(' · ')}
              </div>
            )}
            {report.fallback_note && (
              <p className="warn small" style={{ margin: '6px 0 0' }}>{report.fallback_note}</p>
            )}
          </div>

          {/* 4 Specialist Analysts */}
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

          {/* Bull vs Bear Debate */}
          <div
            style={{
              display: 'grid',
              gridTemplateColumns: compact ? '1fr' : '1fr 1fr',
              gap: 8,
            }}
          >
            <div className="research-card" style={{ borderLeft: '3px solid #2ea043', padding: '8px 10px', margin: 0 }}>
              <b className="small up">{report.debate.bull?.title || '🐂 강세론 (매수 찬성)'}</b>
              <ul className="small" style={{ margin: '4px 0 0', paddingLeft: 16 }}>
                {(report.debate.bull?.points ?? []).map((p, idx) => (
                  <li key={idx}>{p}</li>
                ))}
              </ul>
            </div>
            <div className="research-card" style={{ borderLeft: '3px solid #f85149', padding: '8px 10px', margin: 0 }}>
              <b className="small down">{report.debate.bear?.title || '🐻 약세론 (매수 반대 · 반박)'}</b>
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
