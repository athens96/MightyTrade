import { useEffect, useState, type FormEvent } from 'react'
import { mcpApi, type McpScope, type McpTokenItem } from '../../api/mcp'
import { copyTextSafely } from '../../lib/clipboard'
import {
  buildMcpClientConfig,
  MCP_CLIENT_GUIDES,
  MCP_SCOPE_META,
  mcpEndpointUrl,
  scopeLabel,
  type McpClientKind,
} from '../../lib/mcpGuide'

export default function McpDeskPanel() {
  const [tokens, setTokens] = useState<McpTokenItem[]>([])
  const [label, setLabel] = useState('내 AI 퀀트 데스크')
  const [scopes, setScopes] = useState<McpScope[]>(['read', 'paper'])
  const [freshToken, setFreshToken] = useState<string | null>(null)
  const [clientTab, setClientTab] = useState<McpClientKind>('claude')
  const [copied, setCopied] = useState('')
  const [copyErr, setCopyErr] = useState('')
  const [busy, setBusy] = useState(false)
  const [msg, setMsg] = useState<{ ok: boolean; text: string } | null>(null)

  const handleCopy = async (key: string, text: string) => {
    setCopyErr('')
    const ok = await copyTextSafely(text)
    if (ok) {
      setCopied(key)
      setTimeout(() => setCopied((cur) => (cur === key ? '' : cur)), 2200)
    } else {
      setCopyErr('자동 복사에 실패했습니다 — 브라우저 권한을 확인하거나 텍스트를 직접 선택해 복사해 주세요.')
    }
  }

  const load = () => {
    mcpApi
      .listTokens()
      .then((r) => setTokens(r.items))
      .catch(() => undefined)
  }

  useEffect(() => {
    load()
  }, [])

  const toggleScope = (sc: McpScope) => {
    if (sc === 'read') return // read is always required
    setScopes((prev) => (prev.includes(sc) ? prev.filter((s) => s !== sc) : [...prev, sc]))
  }

  const issue = async (e: FormEvent) => {
    e.preventDefault()
    setBusy(true)
    setMsg(null)
    try {
      const res = await mcpApi.createToken(label.trim() || 'AI 퀀트 데스크', scopes)
      setFreshToken(res.token)
      setTokens((prev) => [res.item, ...prev])
      setMsg({ ok: true, text: '새 MCP 토큰이 발급되었습니다. 아래 토큰은 지금 한 번만 표시되니 안전하게 복사하세요.' })
    } catch (err) {
      setMsg({ ok: false, text: (err as Error).message })
    } finally {
      setBusy(false)
    }
  }

  const revoke = async (id: string, name: string) => {
    if (!confirm(`'${name}' MCP 토큰을 폐기할까요? 연결된 AI 클라이언트에서 즉시 접근이 차단됩니다.`)) return
    setBusy(true)
    setMsg(null)
    try {
      await mcpApi.revokeToken(id)
      setTokens((prev) => prev.filter((t) => t.id !== id))
      setMsg({ ok: true, text: `'${name}' 토큰을 폐기했습니다.` })
    } catch (err) {
      setMsg({ ok: false, text: (err as Error).message })
    } finally {
      setBusy(false)
    }
  }

  const origin = typeof window !== 'undefined' ? window.location.origin : 'https://mightytrade.duckdns.org'
  const endpoint = mcpEndpointUrl(origin)
  const configSnippet = buildMcpClientConfig(clientTab, origin, freshToken)
  const guide = MCP_CLIENT_GUIDES[clientTab]

  return (
    <section className="panel" style={{ marginTop: 18 }}>
      <div className="account-head" style={{ flexWrap: 'wrap', gap: 8 }}>
        <h3 style={{ margin: 0 }}>🤖 AI 퀀트 데스크 (MightyTrade MCP 서버 연동)</h3>
        <span className="risk-audit-badge pass" title="무인 실거래 직접 주문은 MCP에서 영구 차단됩니다">
          🛡️ 실거래 무인 주문 차단 보장
        </span>
      </div>
      <p className="muted small" style={{ marginTop: 6 }}>
        Claude Desktop · ChatGPT · Gemini(Antigravity)에 마이티 트레이드를 MCP로 연결하면, 별도 LLM API 비용 없이
        자연어로 <b>시세 진단·종목 발굴·백테스트·18종 전략 토너먼트·6-Gate 검열·모의 봇 생성</b>을 직접 실행할 수 있습니다.
        보안 원칙상 <b>실거래 직접 주문은 영구 차단</b>되며 반자동 제안 승인도 반드시 사용자 OTP가 필요합니다.
      </p>

      <form onSubmit={issue} style={{ marginTop: 10 }}>
        <div className="modal-grid">
          <label title="어느 AI 앱에서 쓸 토큰인지 알아보기 쉬운 이름을 붙입니다">
            <span>토큰 이름</span>
            <input
              value={label}
              maxLength={60}
              onChange={(e) => setLabel(e.target.value)}
              placeholder="예: Claude Desktop 맥북"
            />
          </label>
        </div>
        <div style={{ display: 'flex', flexDirection: 'column', gap: 6, margin: '8px 0 10px' }}>
          {MCP_SCOPE_META.map((sc) => (
            <label key={sc.id} className="check small" title={sc.desc}>
              <input
                type="checkbox"
                checked={scopes.includes(sc.id)}
                disabled={sc.id === 'read'}
                onChange={() => toggleScope(sc.id)}
              />
              <span>
                <b>{sc.label}</b> <span className="muted">— {sc.desc}</span>
              </span>
            </label>
          ))}
        </div>
        <button type="submit" className="primary" disabled={busy}>
          {busy ? '발급 중…' : '🔑 새 MCP 토큰 발급'}
        </button>
      </form>

      {msg && <p className={msg.ok ? 'ok' : 'error'} style={{ marginTop: 8 }}>{msg.text}</p>}
      {copyErr && <p className="warn-text small" style={{ marginTop: 6 }}>⚠️ {copyErr}</p>}

      {freshToken && (
        <div className="panel" style={{ marginTop: 10, borderColor: '#3fb950', background: 'rgba(63,185,80,.06)' }}>
          <div className="account-head" style={{ gap: 8, flexWrap: 'wrap' }}>
            <b className="small">방금 발급된 MCP 토큰 (지금만 확인 가능):</b>
            <code style={{ wordBreak: 'break-all' }}>{freshToken}</code>
            <button
              type="button"
              className="small primary"
              onClick={() => void handleCopy('tok', freshToken)}
            >
              {copied === 'tok' ? '복사됨 ✓' : '토큰 복사'}
            </button>
          </div>
        </div>
      )}

      <div style={{ marginTop: 14 }}>
        <h4 style={{ margin: '0 0 6px' }}>발급된 MCP 토큰 ({tokens.length}개)</h4>
        {tokens.length === 0 ? (
          <p className="muted small">발급된 토큰이 없습니다. 위 버튼으로 새 토큰을 발급하세요.</p>
        ) : (
          <div className="trades-wrap">
            <table className="trades left-first">
              <thead>
                <tr>
                  <th>이름</th>
                  <th>접두사</th>
                  <th>허용 스코프</th>
                  <th>최근 사용</th>
                  <th>관리</th>
                </tr>
              </thead>
              <tbody>
                {tokens.map((t) => (
                  <tr key={t.id}>
                    <td><b>{t.label}</b></td>
                    <td><code>{t.prefix}</code></td>
                    <td className="small">{t.scopes.map(scopeLabel).join(' · ')}</td>
                    <td className="small muted">
                      {t.last_used_at ? new Date(t.last_used_at).toLocaleString('ko-KR') : '미사용'}
                    </td>
                    <td>
                      <button
                        type="button"
                        className="small danger"
                        disabled={busy}
                        onClick={() => revoke(t.id, t.label)}
                      >
                        폐기
                      </button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </div>

      <div style={{ marginTop: 14 }}>
        <div className="account-head" style={{ flexWrap: 'wrap', gap: 8, marginBottom: 6 }}>
          <h4 style={{ margin: 0 }}>📘 AI 클라이언트 연결 가이드</h4>
          <div className="tabs">
            {(
              [
                ['claude', 'Claude Desktop'],
                ['chatgpt', 'ChatGPT'],
                ['gemini', 'Gemini / Antigravity'],
              ] as [McpClientKind, string][]
            ).map(([k, lbl]) => (
              <button
                key={k}
                type="button"
                className={clientTab === k ? 'active small' : 'small'}
                onClick={() => setClientTab(k)}
              >
                {lbl}
              </button>
            ))}
          </div>
        </div>
        <p className="small muted" style={{ margin: '0 0 6px', wordBreak: 'break-all' }}>
          <b>MCP Endpoint URL:</b> <code>{endpoint}</code>{' '}
          <button
            type="button"
            className="small"
            onClick={() => void handleCopy('url', endpoint)}
          >
            {copied === 'url' ? '복사됨 ✓' : 'URL 복사'}
          </button>
        </p>
        <ol className="small muted" style={{ margin: '0 0 8px', paddingLeft: 18 }}>
          {guide.steps.map((st, idx) => (
            <li key={idx}>{st}</li>
          ))}
        </ol>
        <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', marginBottom: 4 }}>
          <span className="small muted"><b>{guide.title}</b> 설정 JSON</span>
          <button
            type="button"
            className="small"
            onClick={() => void handleCopy('cfg', configSnippet)}
          >
            {copied === 'cfg' ? 'JSON 복사됨 ✓' : '설정 JSON 복사'}
          </button>
        </div>
        <pre className="small" style={{ background: '#0d1117', padding: 10, borderRadius: 6, overflowX: 'auto', margin: 0 }}>
          {configSnippet}
        </pre>
      </div>
    </section>
  )
}
