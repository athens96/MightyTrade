import { api } from './client'
import type { Market } from './types'
import { orderRows } from '../lib/accountSummary'

type N = number | null

export interface TradingStatus {
  unlocked: boolean
  unlocked_until: string | null
  today_orders: number
  limits: { max_orders_per_day: number; max_order_krw: number; max_order_usd: number; unlock_minutes: number }
}

export type OrderDestination = 'toss_live' | 'kiwoom_live' | 'kiwoom_mock'
export type Side = 'BUY' | 'SELL'
export type OrderType = 'LIMIT' | 'MARKET'

export interface OrderRequest {
  preview_token?: string
  market: Market
  symbol: string
  side: Side
  order_type: OrderType
  quantity: number
  price?: number
  time_in_force?: 'DAY' | 'OPG' | 'CLS'
  confirm_high_value?: boolean
  dry_run?: boolean
}

export interface OrderPreview {
  destination?: OrderDestination
  preview_token?: string
  preview_expires_at?: number
  dry_run: boolean
  market: Market
  payload: { clientOrderId: string; symbol: string; side: Side; orderType: OrderType; quantity: string; price?: string; timeInForce: string }
  checks: { current_price: number; price: N; estimated_value: number; currency: string; session: { open: boolean; label: string } | null }
  warnings: string[]
  result?: { orderId: string }
}

export interface Order {
  destination?: OrderDestination
  edit_token?: string
  orderId: string
  symbol: string
  side: Side
  orderType: OrderType
  timeInForce: string
  status: string
  price?: N
  quantity: number
  currency: 'KRW' | 'USD'
  orderedAt?: string
  createdAt?: string
  canceledAt?: string | null
  filledQuantity?: number
  averageFilledPrice?: N
  execution?: { filledQuantity: number; averageFilledPrice: N; filledAmount?: N; commission?: N; tax?: N; filledAt?: string | null }
}

export interface Submission {
  destination?: OrderDestination | null
  created_at: string | null
  status: 'accepted' | 'pending' | 'unconfirmed' | 'rejected' | 'legacy'
  side: Side
  market: Market
  symbol: string
  kind: 'order' | 'conditional_single' | 'conditional_oco'
  source: 'bot' | 'manual'
  broker: 'toss' | 'kiwoom' | null
  broker_order_id: string | null
  quantity: number | null
  order_type: OrderType
  estimated_value: number | null
}

export const tradingApi = {
  status: (signal?: AbortSignal) => api<TradingStatus>('/trading/status', { cache: 'no-store', signal }),
  submissions: (signal?: AbortSignal) => api<{ items: Submission[] }>('/trading/submissions', { cache: 'no-store', signal }),
  unlock: (otp_code: string) => api<TradingStatus>('/trading/unlock', { method: 'POST', json: { otp_code } }),
  lock: () => api<TradingStatus>('/trading/lock', { method: 'POST' }),
  order: (req: OrderRequest) => api<OrderPreview>('/trading/orders', { method: 'POST', json: req }),
  orders: (status: 'OPEN' | 'CLOSED', signal?: AbortSignal) =>
    api<{ items: Order[]; warnings?: string[] }>(`/trading/orders?status=${status}`, { cache: 'no-store', signal })
      .then(r => ({ items: orderRows(r), warnings: Array.isArray(r.warnings) ? r.warnings.filter(w => typeof w === 'string') : [] })),
  cancel: (order: Order) => api<{ result: { orderId: string } }>(`/trading/orders/${encodeURIComponent(order.orderId)}/cancel`,
    { method: 'POST', json: { edit_token: order.edit_token } }),
  modify: (order: Order, body: { price: number; quantity: number; order_type: 'LIMIT'; confirm_high_value: boolean }) =>
    api<{ result: { orderId: string } }>(`/trading/orders/${encodeURIComponent(order.orderId)}/modify`,
      { method: 'POST', json: { ...body, edit_token: order.edit_token } }),
}

export const ORDER_STATUS: Record<string, string> = {
  OPEN: '미체결', ACCEPTED: '접수', PARTIAL: '부분 체결', PARTIALLY_FILLED: '부분 체결', CANCELLED: '취소',
  PENDING: '접수', PARTIAL_FILLED: '부분 체결', FILLED: '체결', CANCELED: '취소', REJECTED: '거부', PENDING_CANCEL: '취소 중',
  PENDING_REPLACE: '정정 중', REPLACED: '정정됨', CANCEL_REJECTED: '취소 거부', REPLACE_REJECTED: '정정 거부',
}
