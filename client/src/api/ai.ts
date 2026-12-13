import { api } from './client'
import type { Market } from './types'

export type LlmProvider = 'openai' | 'anthropic' | 'gemini'

export interface LlmProviderStatus {
  provider: LlmProvider
  label: string
  configured: boolean
}

export interface LlmSettingsView {
  configured: boolean
  providers: Record<LlmProvider, LlmProviderStatus>
}

export interface CommitteeAnalyst {
  role: 'technical' | 'fundamental' | 'news_macro' | 'risk' | string
  title: string
  stance: 'bullish' | 'neutral' | 'cautious' | 'bearish' | string
  score: number
  summary: string
}

export interface CommitteeOrderContext {
  side?: 'BUY' | 'SELL' | string
  qty?: number
  price?: number | null
  reason?: string
}

export interface CommitteeReport {
  market: Market
  symbol: string
  name: string
  price: number
  change_1d_pct: number
  engine: 'quant_committee'
  score?: number
  simulated?: boolean
  generated_at: string
  cached: boolean
  verdict: 'BUY' | 'HOLD' | 'CAUTION' | 'AVOID' | string
  verdict_label: string
  headline_ko: string
  summary_ko: string
  action_plan_ko: string
  analysts: CommitteeAnalyst[]
  debate: {
    bull: { title: string; points: string[] }
    bear: { title: string; points: string[] }
  }
  watch_points: string[]
  safety_notice: string
}

export const aiApi = {
  getLlm: () => api<LlmSettingsView>('/users/me/llm'),
  deleteLlm: (provider: LlmProvider) =>
    api<LlmSettingsView>(`/users/me/llm?provider=${encodeURIComponent(provider)}`, { method: 'DELETE' }),
  diagnose: ({ market, symbol, force_refresh, order_context }: {
    market: Market
    symbol: string
    force_refresh?: boolean
    order_context?: CommitteeOrderContext
  }) => api<CommitteeReport>('/ai/committee/diagnose', {
    method: 'POST',
    // Older servers may otherwise select a saved external provider automatically.
    json: { market, symbol, mode: 'quant', force_refresh, order_context },
  }),
}
