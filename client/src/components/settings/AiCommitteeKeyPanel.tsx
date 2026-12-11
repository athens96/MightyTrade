import { useEffect, useState, type FormEvent } from 'react'
import { aiApi, type LlmProvider, type LlmSettingsView } from '../../api/ai'

const MODEL_PRESETS: Record<LlmProvider, string[]> = {
  openai: ['gpt-4o-mini', 'gpt-4o', 'gpt-4.1-mini'],
  anthropic: ['claude-3-5-haiku-latest', 'claude-sonnet-4-20250514'],
  gemini: ['gemini-2.0-flash', 'gemini-2.5-flash'],
}

const KEY_HINT: Record<LlmProvider, string> = {
  openai: 'OpenAI Platform (platform.openai.com)에서 발급한 sk-... 키',
  anthropic: 'Anthropic Console (console.anthropic.com)에서 발급한 sk-ant-... 키',
  gemini: 'Google AI Studio (aistudio.google.com)에서 발급한 AIza... 키',
}

export default function AiCommitteeKeyPanel() {
  const [view, setView] = useState<LlmSettingsView | null>(null)
  const [provider, setProvider] = useState<LlmProvider>('openai')
  const [apiKey, setApiKey] = useState('')
  const [model, setModel] = useState('gpt-4o-mini')
  const [busy, setBusy] = useState(false)
  const [msg, setMsg] = useState<{ ok: boolean; text: string } | null>(null)

  const syncForm = (v: LlmSettingsView, target?: LlmProvider) => {
    setView(v)
    const p = target ?? v.active_provider ?? provider
    setProvider(p)
    const cur = v.providers?.[p]
    if (cur) setModel(cur.model || cur.default_model)
  }

  useEffect(() => {
    aiApi
      .getLlm()
      .then((v) => syncForm(v))
      .catch(() => undefined)
  }, [])

  const selectProvider = (p: LlmProvider) => {
    setProvider(p)
    setApiKey('')
    setMsg(null)
    const cur = view?.providers?.[p]
    setModel(cur?.model || cur?.default_model || MODEL_PRESETS[p][0])
  }

  const current = view?.providers?.[provider]
  const activeLabel = view?.active_provider
    ? view.providers?.[view.active_provider]?.label ?? view.active_provider
    : null

  const save = async (e: FormEvent) => {
    e.preventDefault()
    if (!current?.configured && !apiKey.trim()) {
      setMsg({ ok: false, text: '처음 등록할 때는 API 키를 입력해야 합니다.' })
      return
    }
    setBusy(true)
    setMsg(null)
    try {
      const next = await aiApi.saveLlm({
        provider,
        api_key: apiKey.trim() || undefined,
        model: model.trim() || undefined,
        set_active: true,
      })
      syncForm(next, provider)
      setApiKey('')
      setMsg({
        ok: true,
        text: `${current?.label ?? provider} 키가 암호화되어 저장되었고 기본 투자위원회 AI로 활성화되었습니다.`,
      })
    } catch (err) {
      setMsg({ ok: false, text: (err as Error).message })
    } finally {
      setBusy(false)
    }
  }

  const remove = async () => {
    if (!confirm(`${current?.label ?? provider} API 키를 서버에서 완전히 삭제할까요?`)) return
    setBusy(true)
    setMsg(null)
    try {
      const next = await aiApi.deleteLlm(provider)
      syncForm(next, provider)
      setApiKey('')
      setMsg({ ok: true, text: `${current?.label ?? provider} API 키를 삭제했습니다.` })
    } catch (err) {
      setMsg({ ok: false, text: (err as Error).message })
    } finally {
      setBusy(false)
    }
  }

  return (
    <section className="panel" style={{ marginTop: 18 }}>
      <div className="account-head" style={{ flexWrap: 'wrap', gap: 8 }}>
        <h3 style={{ margin: 0 }}>🏛️ AI 투자위원회 API 키 (BYOK · 선택 사항)</h3>
        <span
          className={`risk-audit-badge ${view?.configured ? 'pass' : 'warn'}`}
          title="API 키가 없어도 무료 퀀트 기본 엔진으로 투자위원회 진단을 바로 쓸 수 있으며, 내 LLM 키를 넣으면 심층 자연어 찬반 토론 리포트가 생성됩니다"
        >
          {view?.configured
            ? `✓ 연동됨 (${activeLabel})`
            : '미연동 · 무료 퀀트 기본 엔진 동작 중'}
        </span>
      </div>
      <p className="muted small" style={{ marginTop: 6 }}>
        OpenAI · Anthropic(Claude) · Google(Gemini) 중 내가 보유한 API 키(BYOK)를 등록하면,
        종목 상세와 반자동 주문 승인 카드에서 <b>기술적·재무·뉴스·리스크 4인 분석가 + 강세/약세 찬반 토론</b>을
        자연어 심층 리포트로 받아볼 수 있습니다. 키는 서버 DB에 <b>Fernet 대칭키로 암호화</b>해 저장하며,
        등록하지 않아도 무료 퀀트 기본 엔진으로 즉시 진단이 작동합니다.
      </p>

      <div className="tabs" style={{ marginTop: 10, marginBottom: 10 }}>
        {(['openai', 'anthropic', 'gemini'] as LlmProvider[]).map((p) => {
          const item = view?.providers?.[p]
          const active = view?.active_provider === p
          const label =
            p === 'openai' ? 'OpenAI (GPT)' : p === 'anthropic' ? 'Anthropic (Claude)' : 'Google (Gemini)'
          return (
            <button
              key={p}
              type="button"
              className={provider === p ? 'active' : ''}
              title={`${label} API 키를 설정하거나 활성 AI로 전환합니다`}
              onClick={() => selectProvider(p)}
            >
              {label}
              {item?.configured && (
                <span className="small" style={{ marginLeft: 5, opacity: 0.85 }}>
                  {active ? '● 활성' : '✓'}
                </span>
              )}
            </button>
          )
        })}
      </div>

      <form onSubmit={save}>
        <div className="modal-grid">
          <label title={KEY_HINT[provider]}>
            <span>
              API 키{' '}
              {current?.configured && current.api_key_masked && (
                <small className="muted">(현재: {current.api_key_masked})</small>
              )}
            </span>
            <input
              type="password"
              autoComplete="off"
              value={apiKey}
              onChange={(e) => setApiKey(e.target.value)}
              placeholder={
                current?.configured
                  ? '비워두면 기존 암호화 키 유지 (모델/활성 변경만 저장)'
                  : KEY_HINT[provider]
              }
            />
          </label>
          <label title="투자위원회 토론 생성에 사용할 모델 이름입니다. 가성비 빠른 모델(mini/haiku/flash)을 권장합니다">
            <span>모델 이름</span>
            <input
              value={model}
              maxLength={80}
              onChange={(e) => setModel(e.target.value)}
              placeholder={MODEL_PRESETS[provider][0]}
            />
          </label>
        </div>

        <div style={{ display: 'flex', flexWrap: 'wrap', gap: 6, marginTop: 6, marginBottom: 10 }}>
          <span className="muted small" style={{ alignSelf: 'center' }}>추천 모델:</span>
          {MODEL_PRESETS[provider].map((m) => (
            <button
              key={m}
              type="button"
              className={`small ${model === m ? 'active' : ''}`}
              title={`모델을 ${m}으로 선택합니다`}
              onClick={() => setModel(m)}
            >
              {m}
            </button>
          ))}
        </div>

        <div className="modal-actions" style={{ justifyContent: 'flex-start' }}>
          <button
            type="submit"
            className="primary"
            disabled={busy}
            title="입력한 API 키를 암호화해 저장하고 AI 투자위원회 기본 엔진으로 활성화합니다"
          >
            {busy ? '저장 중…' : current?.configured ? '저장 · 기본 AI로 활성화' : '암호화 저장 및 활성화'}
          </button>
          {current?.configured && (
            <button
              type="button"
              className="danger"
              disabled={busy}
              title="저장된 이 제공사의 API 키를 즉시 삭제합니다"
              onClick={remove}
            >
              키 삭제
            </button>
          )}
        </div>
      </form>
      {msg && <p className={msg.ok ? 'ok' : 'error'} style={{ marginTop: 8 }}>{msg.text}</p>}
    </section>
  )
}
