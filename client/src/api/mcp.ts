import { api } from './client'

export type McpScope = 'read' | 'paper' | 'semi_propose'

export interface McpTokenItem {
  id: string
  label: string
  prefix: string
  scopes: McpScope[]
  created_at: string
  last_used_at: string | null
}

export interface McpTokenListResponse {
  endpoint: string
  protocol_version: string
  items: McpTokenItem[]
}

export const mcpApi = {
  listTokens: () => api<McpTokenListResponse>('/mcp/tokens'),
  createToken: (label: string, scopes: McpScope[]) =>
    api<{ token: string; item: McpTokenItem }>('/mcp/tokens', {
      method: 'POST',
      json: { label, scopes },
    }),
  revokeToken: (tokenId: string) =>
    api<{ ok: boolean }>(`/mcp/tokens/${encodeURIComponent(tokenId)}`, {
      method: 'DELETE',
    }),
}
