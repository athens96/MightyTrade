import { useEffect, useState } from 'react'
import { aiApi, type LlmProviderStatus, type LlmSettingsView } from '../../api/ai'

export default function InactiveKeysPanel() {
  const [view, setView] = useState<LlmSettingsView | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const [notice, setNotice] = useState('')

  useEffect(() => {
    let active = true
    void aiApi.getLlm().then(
      result => { if (active) setView(result) },
      () => { if (active) setError('이전에 저장한 외부 AI 키가 있는지 확인할 수 없습니다.') },
    )
    return () => { active = false }
  }, [])

  const remove = async ({ provider, label }: LlmProviderStatus) => {
    if (!window.confirm(`마이티 트레이드에 저장된 ${label} 키를 삭제할까요? 제공처에서 발급한 키는 그대로 유지됩니다.`)) return
    setBusy(true)
    setNotice('')
    setError('')
    try {
      setView(await aiApi.deleteLlm(provider))
      setNotice(`${label} 키를 마이티 트레이드에서 삭제했습니다.`)
    } catch {
      setError('키를 삭제하지 못했습니다. 다시 시도해 주세요.')
    } finally {
      setBusy(false)
    }
  }

  if (!view?.configured && !notice && !error) return null
  return (
    <section className="panel" style={{ marginTop: 18 }}>
      <h3>이전에 저장한 외부 AI 키</h3>
      {view?.configured && (
        <>
          <p className="muted small">종목 진단에는 이 키를 사용하지 않습니다. 필요한 경우 저장된 키를 하나씩 삭제할 수 있습니다.</p>
          {Object.values(view.providers).filter(item => item.configured).map(item => (
            <div key={item.provider} className="account-head">
              <span>{item.label} · 사용 안 함</span>
              <button type="button" className="small danger" disabled={busy}
                aria-label={`${item.label} 저장된 키 삭제`} onClick={() => void remove(item)}>저장된 키 삭제</button>
            </div>
          ))}
        </>
      )}
      {error && <p className="error small" role="alert">{error}</p>}
      {notice && <p className="small" role="status">{notice}</p>}
    </section>
  )
}
