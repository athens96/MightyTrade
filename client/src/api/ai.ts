import { api } from './client'
import type { Market } from './types'

export type LlmProvider = 'openai' | 'anthropic' | 'gemini'

export interface LlmProviderStatus {
  provider: LlmProvider
  label: string
  configured: boolean
  api_key_masked: string | null
  model: string
  default_model: string
  updated_at: string | null
}

export interface LlmSettingsView {
  configured: boolean
  active_provider: LlmProvider | null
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
  engine: string
  engine_label: string
  fallback_note: string | null
  generated_at: string
  cached: boolean
  verdict: 'BUY' | 'HOLD' | 'CAUTION' | 'AVOID' | string
  verdict_label: string
  confidence_pct: number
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
  saveLlm: (body: {
    provider: LlmProvider
    api_key?: string
    model?: string
    set_active?: boolean
  }) => api<LlmSettingsView>('/users/me/llm', { method: 'PUT', json: body }),
  deleteLlm: (provider?: LlmProvider) =>
    api<LlmSettingsView>(provider ? `/users/me/llm?provider=${provider}` : '/users/me/llm', {
      method: 'DELETE',
    }),
  diagnose: (body: {
    market: Market
    symbol: string
    mode?: 'auto' | 'quant'
    force_refresh?: boolean
    provider?: LlmProvider
    order_context?: CommitteeOrderContext
  }) => api<CommitteeReport>('/ai/committee/diagnose', { method: 'POST', json: body }),
}
