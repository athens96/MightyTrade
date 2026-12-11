import { useEffect, useState } from 'react'
import {
  autotradeApi,
  type ExposureGuardConfig,
  type ExposureGuardOverview,
  type ExposureScopeSnapshot,
} from '../../api/autotrade'

const EMPTY_CONFIG: ExposureGuardConfig = {
  enabled: false,
  enforce_paper: false,
  max_symbol_krw: 0,
  max_symbol_usd: 0,
  max_symbol_weight_pct: 0,
  max_total_invested_krw: 0,
  max_total_invested_usd: 0,
  max_concurrent_symbols: 0,
  max_sector_weight_pct: 0,
}

const fmtAmt = (currency: 'KRW' | 'USD', v: number) =>
  currency === 'KRW'
    ? `${Math.round(v).toLocaleString()}원`
    : `$${v.toLocaleString(undefined, { maximumFractionDigits: 2 })}`

function ScopeExposureCard({
  scope,
  cfg,
}: {
  scope: ExposureScopeSnapshot
  cfg: ExposureGuardConfig
}) {
  const isReal = scope.funding === 'real'
  const isKr = scope.market === 'KR'
  const title = `${isReal ? '💰 실제' : '🧪 가상'} · ${isKr ? '🇰🇷 국내' : '🇺🇸 미국'}`

  if (scope.bots_count === 0) {
    return (
      <div className={`funding-sheet-card ${scope.funding}`} style={{ padding: 12 }}>
        <div className="small">
          <b>{title}</b> <span className="muted">· 등록된 봇 없음</span>
        </div>
      </div>
    )
  }

  return (
    <div className={`funding-sheet-card ${scope.funding}`} style={{ padding: 12 }}>
      <div
        className="row"
        style={{ justifyContent: 'space-between', alignItems: 'center', flexWrap: 'wrap', gap: 6, marginBottom: 8 }}
      >
        <div>
          <b className={isReal ? 'funding-text-real' : 'funding-text-virtual'}>{title}</b>{' '}
          <span className="muted small">
            · 봇 {scope.bots_count}개 · 보유 {scope.held_symbols_count}종목
            {cfg.enabled && cfg.max_concurrent_symbols > 0 ? ` / 한도 ${cfg.max_concurrent_symbols}종목` : ''}
          </span>
        </div>
        <div className="small">
          투자 합계 <b>{fmtAmt(scope.currency, scope.total_invested)}</b>{' '}
          <span className="muted">
            / {scope.max_total_invested > 0
              ? `한도 ${fmtAmt(scope.currency, scope.max_total_invested)}`
              : `원금 ${fmtAmt(scope.currency, scope.total_capital)}`}
            {scope.total_utilization_pct != null ? ` (${scope.total_utilization_pct.toFixed(1)}%)` : ''}
          </span>
        </div>
      </div>

      {scope.symbols.length === 0 ? (
        <p className="muted small" style={{ margin: 0 }}>
          현재 보유 중이거나 매수 대기 중인 종목이 없습니다.
        </p>
      ) : (
        <div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fit, minmax(220px, 1fr))', gap: 12 }}>
          <div>
            <div className="muted small" style={{ marginBottom: 4 }}>종목별 합산 노출 (미체결 매수 포함)</div>
            <div style={{ display: 'flex', flexDirection: 'column', gap: 5 }}>
              {scope.symbols.slice(0, 8).map((s) => (
                <div key={s.symbol} className="small">
                  <div className="row" style={{ justifyContent: 'space-between', gap: 6 }}>
                    <span>
                      <b>{s.symbol}</b>{' '}
                      <span className="muted">({s.sector})</span>
                      {s.bot_count >= 2 && (
                        <span className="badge" style={{ marginLeft: 4 }} title={s.bots.join(', ')}>
                          {s.bot_count}개 봇 중복
                        </span>
                      )}
                      {s.at_limit && <span className="down" style={{ marginLeft: 4 }}>한도 도달</span>}
                    </span>
                    <span>
                      <b>{fmtAmt(scope.currency, s.exposure)}</b>{' '}
                      <span className="muted">({s.weight_pct.toFixed(1)}%)</span>
                    </span>
                  </div>
                  <div style={{ height: 6, borderRadius: 3, background: 'rgba(255,255,255,0.07)', marginTop: 2 }}>
                    <div
                      style={{
                        width: `${Math.min(100, Math.max(3, s.weight_pct))}%`,
                        height: '100%',
                        borderRadius: 3,
                        background: s.at_limit ? '#ef5350' : isReal ? '#f0883e' : '#4fc3f7',
                      }}
                    />
                  </div>
                </div>
              ))}
            </div>
          </div>

          <div>
            <div className="muted small" style={{ marginBottom: 4 }}>섹터별 합산 집중도</div>
            <div style={{ display: 'flex', flexDirection: 'column', gap: 5 }}>
              {scope.sectors.slice(0, 6).map((sec) => (
                <div key={sec.sector} className="small">
                  <div className="row" style={{ justifyContent: 'space-between', gap: 6 }}>
                    <span>
                      <b>{sec.sector}</b>
                      {sec.at_limit && <span className="down" style={{ marginLeft: 4 }}>한도 도달</span>}
                    </span>
                    <span>
                      <b>{sec.weight_pct.toFixed(1)}%</b>{' '}
                      <span className="muted">({fmtAmt(scope.currency, sec.exposure)})</span>
                    </span>
                  </div>
                  <div style={{ height: 6, borderRadius: 3, background: 'rgba(255,255,255,0.07)', marginTop: 2 }}>
                    <div
                      style={{
                        width: `${Math.min(100, Math.max(3, sec.weight_pct))}%`,
                        height: '100%',
                        borderRadius: 3,
                        background: sec.at_limit ? '#ef5350' : '#7aa2f7',
                      }}
                    />
                  </div>
                </div>
              ))}
            </div>
          </div>
        </div>
      )}
    </div>
  )
}

export default function ExposureGuardPanel({
  initial,
  showReal,
  showVirtual,
}: {
  initial?: ExposureGuardOverview
  showReal: boolean
  showVirtual: boolean
}) {
  const [data, setData] = useState<ExposureGuardOverview | null>(initial ?? null)
  const [cfg, setCfg] = useState<ExposureGuardConfig>(initial?.config ?? EMPTY_CONFIG)
  const [saving, setSaving] = useState(false)
  const [msg, setMsg] = useState('')
  const [err, setErr] = useState('')

  useEffect(() => {
    if (initial) {
      setData(initial)
      setCfg(initial.config)
    } else {
      autotradeApi
        .exposureGuard()
        .then((res) => {
          setData(res)
          setCfg(res.config)
        })
        .catch((e) => setErr((e as Error).message))
    }
  }, [initial])

  const save = async () => {
    setSaving(true)
    setMsg('')
    setErr('')
    try {
      const updated = await autotradeApi.updateExposureGuard(cfg)
      setData(updated)
      setCfg(updated.config)
      setMsg('계좌 통합 노출 가드 설정을 저장했습니다. 모든 봇의 다음 신규 매수부터 즉시 적용됩니다.')
    } catch (e) {
      setErr((e as Error).message)
    } finally {
      setSaving(false)
    }
  }

  const numField = (
    label: string,
    key: keyof ExposureGuardConfig,
    step: number,
    tip: string,
    unit: string,
  ) => (
    <label title={tip} style={{ display: 'flex', flexDirection: 'column', gap: 3 }}>
      <span className="small muted">{label} ({unit})</span>
      <input
        type="number"
        min={0}
        step={step}
        value={cfg[key] as number}
        onChange={(e) => setCfg((c) => ({ ...c, [key]: Math.max(0, Number(e.target.value) || 0) }))}
      />
    </label>
  )

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 12, marginTop: 10 }}>
      <div className="card" style={{ padding: 14 }}>
        <div
          className="row"
          style={{ justifyContent: 'space-between', alignItems: 'center', flexWrap: 'wrap', gap: 8, marginBottom: 8 }}
        >
          <div>
            <b>🛡️ 다중 봇 계좌 통합 노출 가드</b>{' '}
            <span className={`badge ${cfg.enabled ? 'up' : ''}`}>
              {cfg.enabled ? '가드 가동 중' : '꺼짐'}
            </span>
          </div>
          <span className="muted small">
            여러 봇이 같은 종목·섹터에 중복 몰빵하는 것을 계좌 전체 합산 기준으로 자동 축소·차단합니다 (0 = 무제한).
          </span>
        </div>

        <div className="row" style={{ gap: 16, flexWrap: 'wrap', marginBottom: 10 }}>
          <label className="check small" title="켜면 단타·스윙·스캘핑·리밸런싱·순환매·적립식 모든 봇의 신규 매수 전 계좌 통합 한도를 검사합니다">
            <input
              type="checkbox"
              checked={cfg.enabled}
              onChange={(e) => setCfg((c) => ({ ...c, enabled: e.target.checked }))}
            />
            <span><b>통합 노출 가드 활성화</b> (실거래 · 반자동 봇 보호)</span>
          </label>
          <label className="check small" title="켜면 모의(가상) 투자 봇에도 동일한 계좌 합산 한도를 적용해 실전처럼 시험할 수 있습니다">
            <input
              type="checkbox"
              checked={cfg.enforce_paper}
              onChange={(e) => setCfg((c) => ({ ...c, enforce_paper: e.target.checked }))}
            />
            <span>가상(모의) 봇에도 동일 한도 적용</span>
          </label>
        </div>

        <div
          style={{
            display: 'grid',
            gridTemplateColumns: 'repeat(auto-fit, minmax(185px, 1fr))',
            gap: 10,
            opacity: cfg.enabled ? 1 : 0.65,
          }}
        >
          {numField(
            '국내 단일 종목 최대 금액',
            'max_symbol_krw',
            100000,
            '여러 국내 봇이 같은 종목을 함께 사더라도 합산 투자금이 이 금액을 넘지 않도록 제한합니다',
            '원',
          )}
          {numField(
            '미국 단일 종목 최대 금액',
            'max_symbol_usd',
            100,
            '여러 미국 봇이 같은 종목을 함께 사더라도 합산 투자금이 이 달러를 넘지 않도록 제한합니다',
            'USD',
          )}
          {numField(
            '단일 종목 최대 비중',
            'max_symbol_weight_pct',
            1,
            '해당 시장 전체 봇 원금 합계 대비 한 종목이 차지할 수 있는 최대 비율(%)입니다 (예: 25%)',
            '%',
          )}
          {numField(
            '국내 계좌 총 투자금 상한',
            'max_total_invested_krw',
            500000,
            '국내 모든 봇의 보유 주식 + 대기 매수 합계가 이 금액을 넘지 않도록 제한합니다',
            '원',
          )}
          {numField(
            '미국 계좌 총 투자금 상한',
            'max_total_invested_usd',
            500,
            '미국 모든 봇의 보유 주식 + 대기 매수 합계가 이 달러를 넘지 않도록 제한합니다',
            'USD',
          )}
          {numField(
            '동시 보유 최대 종목 수',
            'max_concurrent_symbols',
            1,
            '모든 봇을 합쳐 동시에 보유할 수 있는 서로 다른 종목 수 상한입니다 (예: 10종목)',
            '종목',
          )}
          {numField(
            '동일 섹터 최대 비중',
            'max_sector_weight_pct',
            5,
            '반도체·금융·빅테크 등 같은 업종(섹터)에 몰리는 합산 비중 상한(%)입니다 (예: 40%)',
            '%',
          )}
        </div>

        <div className="row" style={{ gap: 10, alignItems: 'center', marginTop: 12, flexWrap: 'wrap' }}>
          <button type="button" className="primary" disabled={saving} onClick={save}>
            {saving ? '저장 중…' : '통합 노출 한도 저장'}
          </button>
          <button
            type="button"
            className="small"
            title="보수적인 추천 기본값(단일 종목 25% · 섹터 40% · 동시 보유 10종목)을 채워 넣습니다"
            onClick={() =>
              setCfg((c) => ({
                ...c,
                enabled: true,
                max_symbol_weight_pct: c.max_symbol_weight_pct || 25,
                max_sector_weight_pct: c.max_sector_weight_pct || 40,
                max_concurrent_symbols: c.max_concurrent_symbols || 10,
              }))
            }
          >
            표준 안전 프리셋 채우기
          </button>
          {msg && <span className="small up">{msg}</span>}
          {err && <span className="small down">{err}</span>}
        </div>
      </div>

      {data && (
        <div className="funding-sheets-stack">
          {showReal && (
            <>
              <ScopeExposureCard scope={data.real.KR} cfg={cfg} />
              <ScopeExposureCard scope={data.real.US} cfg={cfg} />
            </>
          )}
          {showVirtual && (
            <>
              <ScopeExposureCard scope={data.virtual.KR} cfg={cfg} />
              <ScopeExposureCard scope={data.virtual.US} cfg={cfg} />
            </>
          )}
        </div>
      )}
    </div>
  )
}
