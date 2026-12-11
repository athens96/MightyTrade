import { useEffect, useMemo, useState } from 'react'
import { useNavigate } from 'react-router-dom'
import { PREFILL_KEY } from '../../api/autotrade'
import {
  quantApi,
  type BacktestResult,
  type CostDefaults,
  type CustomCompareOp,
  type CustomLogicOp,
  type CustomOperand,
  type CustomOperandKind,
  type CustomOperandMeta,
  type CustomOperatorMeta,
  type CustomRuleCondition,
  type CustomStrategyDef,
  type CustomStrategyTemplate,
  type ExecutionModelConfig,
  type MarketTimingRules,
  type Period,
  type RiskRules,
  type SavedCustomStrategy,
} from '../../api/quant'
import type { Market } from '../../api/types'
import { defaultOperandFor, summarizeCustomStrategyKo } from '../../lib/customStrategy'
import BacktestView from './BacktestView'

interface Props {
  market: Market
  symbol: string
  symbolName: string
  period: Period
  costs: CostDefaults | null
  risk: RiskRules
  marketTiming: MarketTimingRules
  execution?: ExecutionModelConfig
  runTrigger: number
}

const DEFAULT_DEF: CustomStrategyDef = {
  name: '나만의 이평선 + RSI 전략',
  description: '20일선이 60일선을 상향 돌파하고 RSI가 65 미만일 때 매수, 데드크로스 시 매도',
  entry_logic: 'and',
  entry_rules: [
    { left: { kind: 'sma', period: 20 }, op: 'cross_above', right: { kind: 'sma', period: 60 } },
    { left: { kind: 'rsi', period: 14 }, op: 'lt', right: { kind: 'const', value: 65 } },
  ],
  exit_logic: 'or',
  exit_rules: [
    { left: { kind: 'sma', period: 20 }, op: 'cross_below', right: { kind: 'sma', period: 60 } },
  ],
}

function OperandEditor({
  operand,
  catalog,
  onChange,
  sideHint,
}: {
  operand: CustomOperand
  catalog: CustomOperandMeta[]
  onChange: (next: CustomOperand) => void
  sideHint: string
}) {
  const meta = catalog.find((c) => c.kind === operand.kind)
  const isBb = operand.kind === 'bb_upper' || operand.kind === 'bb_lower'
  const showMult = isBb || operand.kind === 'vol_sma' || (operand.mult != null && operand.mult !== 1)

  return (
    <div style={{ display: 'flex', flexWrap: 'wrap', gap: 4, alignItems: 'center', flex: '1 1 200px' }}>
      <select
        value={operand.kind}
        title={`${sideHint}에 사용할 지표를 고릅니다${meta?.hint ? ` (${meta.hint})` : ''}`}
        onChange={(e) => onChange(defaultOperandFor(e.target.value as CustomOperandKind, catalog))}
        style={{ flex: '1 1 130px', minWidth: 120 }}
      >
        {catalog.map((c) => (
          <option key={c.kind} value={c.kind}>
            {c.label}
          </option>
        ))}
      </select>
      {meta?.uses_period && (
        <input
          type="number"
          min={operand.kind === 'ret_pct' ? 1 : operand.kind === 'bb_upper' || operand.kind === 'bb_lower' ? 5 : 2}
          max={operand.kind === 'rsi' ? 100 : operand.kind === 'bb_upper' || operand.kind === 'bb_lower' ? 120 : 250}
          step={1}
          value={operand.period ?? meta.default_period ?? 20}
          title="계산 기간(거래일 수)"
          placeholder="기간"
          onChange={(e) => onChange({ ...operand, period: Math.max(1, Math.round(Number(e.target.value) || 1)) })}
          style={{ width: 64 }}
        />
      )}
      {meta?.uses_value && (
        <input
          type="number"
          step="any"
          value={operand.value ?? 0}
          title="비교 기준 고정 숫자 (예: RSI 30, 수익률 -5)"
          placeholder="숫자"
          onChange={(e) => onChange({ ...operand, value: Number(e.target.value) })}
          style={{ width: 78 }}
        />
      )}
      {showMult && (
        <input
          type="number"
          min={isBb ? 0.5 : 0.1}
          max={isBb ? 5 : 20}
          step={0.1}
          value={operand.mult ?? (isBb ? 2.0 : 1.0)}
          title={isBb ? '볼린저 표준편차 배수(σ)' : '지표에 곱할 배수 (예: 평균 거래량 × 1.5)'}
          placeholder="배수"
          onChange={(e) => onChange({ ...operand, mult: Number(e.target.value) })}
          style={{ width: 64 }}
        />
      )}
    </div>
  )
}

export default function CustomStrategyBuilder({
  market,
  symbol,
  symbolName,
  period,
  costs,
  risk,
  marketTiming,
  execution,
  runTrigger,
}: Props) {
  const navigate = useNavigate()
  const [saved, setSaved] = useState<SavedCustomStrategy[]>([])
  const [operands, setOperands] = useState<CustomOperandMeta[]>([])
  const [operators, setOperators] = useState<CustomOperatorMeta[]>([])
  const [templates, setTemplates] = useState<CustomStrategyTemplate[]>([])
  const [editingId, setEditingId] = useState<string | null>(null)
  const [def, setDef] = useState<CustomStrategyDef>(DEFAULT_DEF)
  const [busy, setBusy] = useState<'save' | 'bt' | 'bot' | null>(null)
  const [msg, setMsg] = useState<{ ok: boolean; text: string } | null>(null)
  const [btResult, setBtResult] = useState<(BacktestResult & { custom_name?: string; summary_ko?: string }) | null>(null)

  const loadCatalog = () => {
    quantApi
      .customStrategies()
      .then((res) => {
        setSaved(res.items)
        setOperands(res.operands)
        setOperators(res.operators)
        setTemplates(res.templates)
      })
      .catch((e) => setMsg({ ok: false, text: (e as Error).message }))
  }

  useEffect(() => {
    loadCatalog()
  }, [])

  const previewKo = useMemo(() => summarizeCustomStrategyKo(def), [def])

  const updateRule = (side: 'entry_rules' | 'exit_rules', idx: number, next: CustomRuleCondition) => {
    setDef((cur) => ({
      ...cur,
      [side]: cur[side].map((r, i) => (i === idx ? next : r)),
    }))
  }

  const addRule = (side: 'entry_rules' | 'exit_rules') => {
    const fallback: CustomRuleCondition =
      side === 'entry_rules'
        ? { left: { kind: 'close' }, op: 'gt', right: { kind: 'sma', period: 20 } }
        : { left: { kind: 'close' }, op: 'lt', right: { kind: 'sma', period: 20 } }
    setDef((cur) => {
      if (cur[side].length >= 8) return cur
      return { ...cur, [side]: [...cur[side], fallback] }
    })
  }

  const removeRule = (side: 'entry_rules' | 'exit_rules', idx: number) => {
    setDef((cur) => ({
      ...cur,
      [side]: cur[side].filter((_, i) => i !== idx),
    }))
  }

  const saveStrategy = async (): Promise<SavedCustomStrategy | null> => {
    setBusy('save')
    setMsg(null)
    try {
      const rec = editingId
        ? await quantApi.updateCustomStrategy(editingId, def)
        : await quantApi.createCustomStrategy(def)
      setEditingId(rec.id)
      setSaved((prev) => [rec, ...prev.filter((x) => x.id !== rec.id)])
      setMsg({ ok: true, text: `'${rec.definition.name}' 전략을 저장했습니다.` })
      return rec
    } catch (e) {
      setMsg({ ok: false, text: (e as Error).message })
      return null
    } finally {
      setBusy(null)
    }
  }

  const runBacktest = async () => {
    if (!symbol.trim()) {
      setMsg({ ok: false, text: '왼쪽에서 백테스트할 종목 코드를 입력하세요.' })
      return
    }
    setBusy('bt')
    setMsg(null)
    try {
      const res = await quantApi.backtestCustomStrategy({
        market,
        symbol: symbol.trim().toUpperCase(),
        period,
        definition: def,
        strategy_id: editingId ? `custom:${editingId}` : undefined,
        capital: costs?.capital,
        commission_pct: costs?.commission_pct,
        tax_pct: costs?.tax_pct,
        slippage_pct: costs?.slippage_pct,
        risk,
        market_timing: marketTiming,
        execution,
      })
      setBtResult(res)
    } catch (e) {
      setMsg({ ok: false, text: (e as Error).message })
    } finally {
      setBusy(null)
    }
  }

  useEffect(() => {
    if (runTrigger > 0) {
      void runBacktest()
    }
  }, [runTrigger])

  const createBotFromCustom = async () => {
    setBusy('bot')
    setMsg(null)
    try {
      const rec = editingId
        ? await quantApi.updateCustomStrategy(editingId, def)
        : await quantApi.createCustomStrategy(def)
      setEditingId(rec.id)
      setSaved((prev) => [rec, ...prev.filter((x) => x.id !== rec.id)])
      sessionStorage.setItem(
        PREFILL_KEY,
        JSON.stringify({
          market,
          symbol: symbol.trim().toUpperCase(),
          strategy: rec.strategy_id,
          name: `${rec.definition.name} · ${symbol.trim().toUpperCase()}`,
          risk,
          market_timing: marketTiming,
        }),
      )
      navigate('/auto')
    } catch (e) {
      setMsg({ ok: false, text: (e as Error).message })
    } finally {
      setBusy(null)
    }
  }

  const deleteSaved = async (item: SavedCustomStrategy) => {
    if (!confirm(`'${item.definition.name}' 커스텀 전략을 삭제할까요?`)) return
    try {
      await quantApi.deleteCustomStrategy(item.id)
      setSaved((prev) => prev.filter((x) => x.id !== item.id))
      if (editingId === item.id) setEditingId(null)
      setMsg({ ok: true, text: `'${item.definition.name}' 전략을 삭제했습니다.` })
    } catch (e) {
      setMsg({ ok: false, text: (e as Error).message })
    }
  }

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
      <div className="panel" style={{ padding: 14 }}>
        <div className="account-head" style={{ flexWrap: 'wrap', gap: 8, marginBottom: 8 }}>
          <h3 style={{ margin: 0 }}>🧩 노코드 커스텀 전략 빌더</h3>
          <span className="risk-audit-badge pass" title="미래 데이터 유출 없이 당일 종가까지로만 계산되는 안전한 JSON 규칙 엔진입니다">
            🛡️ 미래 데이터 차단 · 코딩 불필요
          </span>
          <div className="spacer" />
          <button
            type="button"
            className="small"
            title="빈 새 전략 작성으로 초기화합니다"
            onClick={() => {
              setEditingId(null)
              setDef({ ...DEFAULT_DEF, name: '새 커스텀 전략' })
              setMsg(null)
            }}
          >
            + 새 전략
          </button>
        </div>

        <p className="muted small" style={{ marginTop: 0 }}>
          코딩 없이 이동평균·RSI·볼린저밴드·신고가·거래량·MACD·IBS 블록을 레고처럼 조립해 나만의 일봉 전략을 만들고,
          즉시 6-Gate·CPCV 백테스트 검증 후 모의/자동매매 봇에 바로 연결할 수 있습니다.
        </p>

        {/* Starter Templates */}
        {templates.length > 0 && (
          <div style={{ marginBottom: 12 }}>
            <div className="small muted" style={{ marginBottom: 4 }}>✨ 시작 템플릿 불러오기:</div>
            <div style={{ display: 'flex', flexWrap: 'wrap', gap: 6 }}>
              {templates.map((tpl) => (
                <button
                  key={tpl.id}
                  type="button"
                  className="small"
                  title={tpl.definition.description}
                  onClick={() => {
                    setEditingId(null)
                    setDef(structuredClone(tpl.definition))
                    setMsg({ ok: true, text: `'${tpl.definition.name}' 템플릿을 불러왔습니다. 자유롭게 수정해 백테스트해 보세요.` })
                  }}
                >
                  [{tpl.badge}] {tpl.definition.name}
                </button>
              ))}
            </div>
          </div>
        )}

        {/* Saved Custom Strategies */}
        {saved.length > 0 && (
          <div style={{ marginBottom: 12 }}>
            <div className="small muted" style={{ marginBottom: 4 }}>💾 저장된 내 전략 ({saved.length}):</div>
            <div style={{ display: 'flex', flexWrap: 'wrap', gap: 6 }}>
              {saved.map((item) => (
                <div
                  key={item.id}
                  style={{
                    display: 'inline-flex',
                    alignItems: 'center',
                    gap: 4,
                    border: `1px solid ${editingId === item.id ? 'var(--accent)' : 'var(--border)'}`,
                    borderRadius: 6,
                    padding: '3px 8px',
                    background: editingId === item.id ? 'rgba(56,139,253,0.12)' : 'transparent',
                  }}
                >
                  <button
                    type="button"
                    className="link small"
                    title={item.summary_ko}
                    onClick={() => {
                      setEditingId(item.id)
                      setDef(structuredClone(item.definition))
                      setMsg(null)
                    }}
                  >
                    <b>{item.definition.name}</b>
                  </button>
                  <button
                    type="button"
                    className="link danger-link small"
                    title="이 전략 삭제"
                    onClick={() => void deleteSaved(item)}
                  >
                    ×
                  </button>
                </div>
              ))}
            </div>
          </div>
        )}

        {/* Strategy Name & Description */}
        <div className="modal-grid" style={{ marginBottom: 12 }}>
          <label title="목록과 자동매매 봇에 표시될 전략 이름입니다">
            <span>전략 이름</span>
            <input
              value={def.name}
              maxLength={60}
              onChange={(e) => setDef((c) => ({ ...c, name: e.target.value }))}
              placeholder="예: 20일선 돌파 + 거래량 급증"
            />
          </label>
          <label title="이 전략의 핵심 아이디어를 한 줄로 메모해 두세요">
            <span>한 줄 메모 (선택)</span>
            <input
              value={def.description}
              maxLength={240}
              onChange={(e) => setDef((c) => ({ ...c, description: e.target.value }))}
              placeholder="언제 사고 언제 파는지 간단히 적어두세요"
            />
          </label>
        </div>

        {/* Entry Rules */}
        <div className="panel" style={{ padding: 10, marginBottom: 10, borderLeft: '3px solid #2ea043' }}>
          <div style={{ display: 'flex', flexWrap: 'wrap', alignItems: 'center', gap: 8, marginBottom: 8 }}>
            <b className="small up">📈 매수(진입) 조건 ({def.entry_rules.length}/8)</b>
            <select
              value={def.entry_logic}
              title="여러 매수 조건을 모두 만족해야 살지(AND), 하나만 만족해도 살지(OR) 고릅니다"
              onChange={(e) => setDef((c) => ({ ...c, entry_logic: e.target.value as CustomLogicOp }))}
              style={{ width: 'auto' }}
            >
              <option value="and">모든 조건 충족 시 매수 (AND)</option>
              <option value="or">하나라도 충족 시 매수 (OR)</option>
            </select>
            <div className="spacer" />
            <button
              type="button"
              className="small"
              disabled={def.entry_rules.length >= 8}
              onClick={() => addRule('entry_rules')}
            >
              + 매수 조건 추가
            </button>
          </div>
          <div style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
            {def.entry_rules.map((rule, idx) => (
              <div
                key={`ent-${idx}`}
                style={{
                  display: 'flex',
                  flexWrap: 'wrap',
                  gap: 6,
                  alignItems: 'center',
                  padding: '6px 8px',
                  borderRadius: 6,
                  background: 'rgba(255,255,255,0.02)',
                  border: '1px solid var(--border)',
                }}
              >
                <span className="muted small">#{idx + 1}</span>
                <OperandEditor
                  operand={rule.left}
                  catalog={operands}
                  sideHint="좌변"
                  onChange={(left) => updateRule('entry_rules', idx, { ...rule, left })}
                />
                <select
                  value={rule.op}
                  title="좌변과 우변을 비교하는 방식"
                  onChange={(e) => updateRule('entry_rules', idx, { ...rule, op: e.target.value as CustomCompareOp })}
                  style={{ width: 'auto' }}
                >
                  {operators.map((o) => (
                    <option key={o.op} value={o.op}>
                      {o.label}
                    </option>
                  ))}
                </select>
                <OperandEditor
                  operand={rule.right}
                  catalog={operands}
                  sideHint="우변"
                  onChange={(right) => updateRule('entry_rules', idx, { ...rule, right })}
                />
                <button
                  type="button"
                  className="link danger-link"
                  disabled={def.entry_rules.length <= 1}
                  title="조건 삭제 (매수 조건은 최소 1개 필요)"
                  onClick={() => removeRule('entry_rules', idx)}
                >
                  ×
                </button>
              </div>
            ))}
          </div>
        </div>

        {/* Exit Rules */}
        <div className="panel" style={{ padding: 10, marginBottom: 10, borderLeft: '3px solid #f85149' }}>
          <div style={{ display: 'flex', flexWrap: 'wrap', alignItems: 'center', gap: 8, marginBottom: 8 }}>
            <b className="small down">📉 매도(청산) 조건 ({def.exit_rules.length}/8)</b>
            <select
              value={def.exit_logic}
              title="매도 조건 중 하나라도 맞으면 팔지(OR · 권장), 모두 맞아야 팔지(AND) 고릅니다"
              onChange={(e) => setDef((c) => ({ ...c, exit_logic: e.target.value as CustomLogicOp }))}
              style={{ width: 'auto' }}
            >
              <option value="or">하나라도 충족 시 매도 (OR · 권장)</option>
              <option value="and">모든 조건 충족 시 매도 (AND)</option>
            </select>
            <div className="spacer" />
            <button
              type="button"
              className="small"
              disabled={def.exit_rules.length >= 8}
              onClick={() => addRule('exit_rules')}
            >
              + 매도 조건 추가
            </button>
          </div>
          {def.exit_rules.length === 0 ? (
            <p className="muted small" style={{ margin: 0 }}>
              매도 조건을 비워두면 왼쪽에서 설정한 <b>공통 손절·익절·트레일링 스톱 보호막</b>으로만 청산합니다.
            </p>
          ) : (
            <div style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
              {def.exit_rules.map((rule, idx) => (
                <div
                  key={`ext-${idx}`}
                  style={{
                    display: 'flex',
                    flexWrap: 'wrap',
                    gap: 6,
                    alignItems: 'center',
                    padding: '6px 8px',
                    borderRadius: 6,
                    background: 'rgba(255,255,255,0.02)',
                    border: '1px solid var(--border)',
                  }}
                >
                  <span className="muted small">#{idx + 1}</span>
                  <OperandEditor
                    operand={rule.left}
                    catalog={operands}
                    sideHint="좌변"
                    onChange={(left) => updateRule('exit_rules', idx, { ...rule, left })}
                  />
                  <select
                    value={rule.op}
                    title="좌변과 우변을 비교하는 방식"
                    onChange={(e) => updateRule('exit_rules', idx, { ...rule, op: e.target.value as CustomCompareOp })}
                    style={{ width: 'auto' }}
                  >
                    {operators.map((o) => (
                      <option key={o.op} value={o.op}>
                        {o.label}
                      </option>
                    ))}
                  </select>
                  <OperandEditor
                    operand={rule.right}
                    catalog={operands}
                    sideHint="우변"
                    onChange={(right) => updateRule('exit_rules', idx, { ...rule, right })}
                  />
                  <button
                    type="button"
                    className="link danger-link"
                    title="매도 조건 삭제"
                    onClick={() => removeRule('exit_rules', idx)}
                  >
                    ×
                  </button>
                </div>
              ))}
            </div>
          )}
        </div>

        {/* Plain Korean live rule summary */}
        <div
          className="research-card"
          style={{ padding: '8px 10px', marginBottom: 10 }}
          title="지금 조립한 조건을 쉬운 한국어로 풀이한 요약입니다"
        >
          <div className="small">
            <b className="up">매수:</b> {previewKo.entry}
          </div>
          <div className="small" style={{ marginTop: 2 }}>
            <b className="down">매도:</b> {previewKo.exit}
          </div>
        </div>

        {/* Action buttons */}
        <div style={{ display: 'flex', flexWrap: 'wrap', gap: 8, alignItems: 'center' }}>
          <button
            type="button"
            className="primary"
            disabled={!!busy || !symbol.trim()}
            title={`${symbolName} 종목으로 지금 조립한 커스텀 전략을 즉시 백테스트합니다`}
            onClick={() => void runBacktest()}
          >
            {busy === 'bt' ? '백테스트 계산 중…' : `🧪 ${symbolName} 백테스트 실행`}
          </button>
          <button
            type="button"
            disabled={!!busy}
            title="현재 조건 블록을 내 계정에 저장해 언제든 다시 불러오거나 봇으로 연결합니다"
            onClick={() => void saveStrategy()}
          >
            {busy === 'save' ? '저장 중…' : editingId ? '💾 변경 내용 저장' : '💾 전략 저장'}
          </button>
          <button
            type="button"
            disabled={!!busy || !symbol.trim()}
            title="이 커스텀 전략을 자동 저장한 뒤 모의 자동매매 봇 생성 창으로 이동합니다 (실거래 전환 시 기존 OTP 승인 필수)"
            onClick={() => void createBotFromCustom()}
          >
            {busy === 'bot' ? '준비 중…' : '🤖 이 전략으로 모의 봇 만들기 →'}
          </button>
        </div>
        {msg && <p className={msg.ok ? 'ok small' : 'error small'} style={{ margin: '8px 0 0' }}>{msg.text}</p>}
      </div>

      {btResult && (
        <BacktestView
          result={btResult}
          title={`${symbolName} · 🧩 ${btResult.custom_name || def.name}`}
          onCreateBot={() => void createBotFromCustom()}
        />
      )}
    </div>
  )
}
