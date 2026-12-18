import { api } from './client'
import type { Market } from './types'
import { accountSummary, orderRows, positionsSnapshot } from '../lib/accountSummary'

type N = number | null
export type KrwUsd = { krw: N; usd: N }

export interface Holding {
  symbol: string
  name: string
  currency: 'KRW' | 'USD' | null
  quantity: number
  lastPrice: N
  averagePurchasePrice: N
  marketValue: { amount: N; amountAfterCost: N }
  profitLoss: { amount: N; amountAfterCost: N; ratePct: N; rateAfterCostPct: N }
  dailyProfitLoss: { amount: N; ratePct: N }
}

export interface AccountSummary {
  broker?: 'toss' | 'kiwoom'
  kiwoom_mock?: boolean | null
  holdings: {
    totalPurchaseAmount: KrwUsd
    marketValue: { amount: KrwUsd; amountAfterCost: KrwUsd }
    profitLoss: { amount: KrwUsd; amountAfterCost: KrwUsd; ratePct: N; rateAfterCostPct: N }
    dailyProfitLoss: { amount: KrwUsd; ratePct: N }
    items: Holding[]
  }
  buying_power: { KRW: N; USD: N }
}

export interface ConditionalLeg {
  type: 'STOP' | 'PROFIT_RATE'
  status: string
  orderSide: 'BUY' | 'SELL'
  triggerPrice?: N
  targetProfitRate?: N
  orderPrice?: N
  triggeredOrderId?: string | null
}

export interface ConditionalOrder {
  conditionalOrderId: string
  type: 'SINGLE' | 'OCO' | 'OTO'
  status: 'WATCHING' | 'PAUSED' | 'ORDERING' | 'ORDERED' | 'COMPLETED' | 'EXPIRED'
  symbol: string
  market: Market
  quantity: number
  orderType: 'LIMIT' | 'MARKET'
  expireDate?: string
  first: ConditionalLeg
  second?: ConditionalLeg
  createdAt: string
}

export interface OcoRequest {
  preview_token?: string
  market: Market
  symbol: string
  quantity: number
  take_profit: { trigger: number; price: number }
  stop_loss: { trigger: number; price: number }
  expire_date?: string
  confirm_high_value?: boolean
  dry_run?: boolean
  otp_code?: string
}

export interface OcoResponse {
  dry_run: boolean
  preview_token?: string
  preview_expires_at?: number
  payload: {
    type: 'OCO'
    orderType: 'LIMIT'
    symbol: string
    clientOrderId: string
    quantity: string
    expireDate: string
    first: { orderSide: 'SELL'; triggerPrice: string; orderPrice: string }
    second: { orderSide: 'SELL'; triggerPrice: string; orderPrice: string }
  }
  checks: { current_price: number; sellable_quantity: number; order_value: number; largest_order_value?: number; take_profit_pct: number; stop_loss_pct: number }
  result?: { conditionalOrderId: string }
}

export const accountApi = {
  positions: (signal: AbortSignal) => api<unknown>('/account/positions', { cache: 'no-store', signal }).then(positionsSnapshot),
  summary: (signal?: AbortSignal) => api<unknown>('/account/summary', { cache: 'no-store', signal }).then(accountSummary),
  conditionalOrders: (status: 'OPEN' | 'CLOSED', signal?: AbortSignal) => api<{ items: ConditionalOrder[] }>(`/account/conditional-orders?status=${status}`, { cache: 'no-store', signal }).then(r => ({ items: orderRows(r, 'conditionalOrderId') })),
  oco: (req: OcoRequest) => api<OcoResponse>('/account/conditional-orders/oco', { method: 'POST', json: req }),
  cancelConditional: (id: string) => api<{ ok: true }>(`/account/conditional-orders/${encodeURIComponent(id)}`, { method: 'DELETE' }),
}
