import { useState } from 'react'
import type { RiskAudit } from '../../api/quant'

const ICON: Record<'pass' | 'warn' | 'fail', string> = {
  pass: '✅',
  warn: '⚠️',
  fail: '❌',
}

export default function RiskAuditCard({ audit }: { audit?: RiskAudit }) {
  const [open, setOpen] = useState(true)
  if (!audit || !audit.gates?.length) return null

  const tone = audit.verdict.toLowerCase() // 'pass' | 'caution' | 'fail'

  return (
    <div className={`panel risk-audit risk-audit-${tone}`}>
      <div className="risk-audit-head">
        <div className="risk-audit-title">
          <span className={`risk-audit-badge ${tone}`}>{audit.verdict_label}</span>
          <strong title="《151 Trading Strategies》 리스크 매니저 검열 원칙: 전략 수익이 우연·소수 거래 편중·수수료 착시가 아닌지 6개 관점으로 자동 점검합니다.">
            6-Gate 리스크 매니저 자동 검열
          </strong>
          <span className="muted small">
            통과 {audit.passed} · 주의 {audit.warned} · 탈락 {audit.failed}
          </span>
        </div>
        <button type="button" className="ghost small" onClick={() => setOpen((v) => !v)}>
          {open ? '접기 ▲' : '상세 보기 ▼'}
        </button>
      </div>
      <p className="risk-audit-summary">{audit.summary}</p>
      {open && (
        <>
          <div className="risk-audit-grid">
            {audit.gates.map((g) => (
              <div key={g.id} className={`risk-gate risk-gate-${g.status}`}>
                <div className="risk-gate-top">
                  <span className="risk-gate-name">
                    {ICON[g.status]} {g.title}
                  </span>
                  <strong className="risk-gate-val">{g.value}</strong>
                </div>
                <p className="risk-gate-detail">{g.detail}</p>
              </div>
            ))}
          </div>
          {audit.cpcv?.available && (
            <div
              className={`risk-gate risk-gate-${audit.cpcv.status}`}
              style={{ marginTop: 10 }}
              title="과거 기간을 여러 조각으로 나누어 퍼지·엠바고(경계 데이터 유출 차단) 조합 교차검증을 돌려 '우연히 과거에만 잘 맞은 전략일 확률(PBO)'을 계산합니다"
            >
              <div className="risk-gate-top">
                <span className="risk-gate-name">
                  {ICON[audit.cpcv.status]} 🧪 CPCV 조합 퍼지 과적합 검증 (PBO · {audit.cpcv.splits}조합)
                </span>
                <strong className="risk-gate-val">
                  과적합 위험 {audit.cpcv.pbo_pct != null ? `${audit.cpcv.pbo_pct.toFixed(1)}%` : '-'} · {audit.cpcv.label}
                </strong>
              </div>
              <p className="risk-gate-detail">
                {audit.cpcv.summary_ko}{' '}
                <span className="muted">
                  (OOS 플러스 {audit.cpcv.oos_positive_pct?.toFixed(0) ?? '-'}% · 평균 IS 샤프{' '}
                  {audit.cpcv.mean_is_sharpe?.toFixed(2) ?? '-'} → OOS {audit.cpcv.mean_oos_sharpe?.toFixed(2) ?? '-'} · 퍼지{' '}
                  {audit.cpcv.purge_bars}일/엠바고 {audit.cpcv.embargo_bars}일)
                </span>
              </p>
            </div>
          )}
        </>
      )}
    </div>
  )
}
