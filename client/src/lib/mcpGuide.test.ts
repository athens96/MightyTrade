import { describe, expect, it } from 'vitest'
import {
  buildMcpClientConfig,
  MCP_CLIENT_GUIDES,
  MCP_SCOPE_META,
  mcpEndpointUrl,
  scopeLabel,
} from './mcpGuide'

describe('MT-39 MightyTrade MCP client guides and config builders', () => {
  it('normalizes endpoint URL and generates valid JSON configs for Claude, ChatGPT, and Gemini', () => {
    expect(mcpEndpointUrl('https://mightytrade.duckdns.org///')).toBe('https://mightytrade.duckdns.org/api/mcp')

    const claudeCfg = JSON.parse(buildMcpClientConfig('claude', 'https://mightytrade.duckdns.org', 'mt_mcp_test123'))
    expect(claudeCfg.mcpServers.mightytrade.url).toBe('https://mightytrade.duckdns.org/api/mcp')
    expect(claudeCfg.mcpServers.mightytrade.headers.Authorization).toBe('Bearer mt_mcp_test123')

    const chatgptCfg = JSON.parse(buildMcpClientConfig('chatgpt', 'https://mightytrade.duckdns.org', 'mt_mcp_test123'))
    expect(chatgptCfg.transport).toBe('streamable-http')
    expect(chatgptCfg.auth.token).toBe('mt_mcp_test123')

    const geminiCfg = JSON.parse(buildMcpClientConfig('gemini', 'https://mightytrade.duckdns.org', null))
    expect(geminiCfg.mcpServers.mightytrade.headers.Authorization).toContain('<발급받은_MCP_토큰>')
  })

  it('exposes safe scopes only (no live scope) with Korean guides for all three clients', () => {
    const scopeIds = MCP_SCOPE_META.map((s) => s.id)
    expect(scopeIds).toEqual(['read', 'paper', 'semi_propose'])
    expect(scopeLabel('read')).toBe('조회·분석')
    expect(scopeLabel('paper')).toBe('모의봇 생성')
    expect(scopeLabel('semi_propose')).toBe('반자동 제안')
    expect(MCP_CLIENT_GUIDES.claude.steps.length).toBeGreaterThanOrEqual(3)
    expect(MCP_CLIENT_GUIDES.chatgpt.steps.length).toBeGreaterThanOrEqual(3)
    expect(MCP_CLIENT_GUIDES.gemini.steps.length).toBeGreaterThanOrEqual(3)
  })
})
