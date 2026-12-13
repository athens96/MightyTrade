import type { AccountSummary } from '../api/account'
import type { Order, OrderDestination, OrderPreview, OrderRequest, TradingStatus } from '../api/trading'
import type { Market } from '../api/types'
import { validSymbol } from './marketDesk'

/** Mirror server-rs trading/ticks. The authenticated server preview is checked again on submit. */
export function roundQuote(market: Market, price: number, rule: 'floor' | 'ceil' | 'round' = 'round') {
  const tick = market === 'KR'
    ? [[2000, 1], [5000, 5], [20000, 10], [50000, 50], [200000, 100], [500000, 500]].find(([upper]) => price < upper)?.[1] ?? 1000
    : 1
  const scale = market === 'KR' ? 1 : price < 1 ? 10000 : 100
  const amount = price * scale / tick
  const rounded = rule === 'floor' ? Math.floor(amount + 1e-9)
    : rule === 'ceil' ? Math.ceil(amount - 1e-9) : Math.floor(amount + 0.5 + (market === 'US' ? 1e-9 : 0))
  return rounded * tick / scale
}

interface Confirmation {
  dry_run: boolean
  preview_token?: string
  preview_expires_at?: number
}

export function previewAlive(preview: Confirmation | null, now = Date.now()): boolean {
  return preview?.dry_run === true && !!preview.preview_token && preview.preview_expires_at != null
    && Number.isSafeInteger(preview.preview_expires_at) && preview.preview_expires_at * 1000 > now
}

export function isUnlocked(status: TradingStatus | null, now = Date.now()): boolean {
  return status?.unlocked === true && !!status.unlocked_until && Date.parse(status.unlocked_until) > now
}

export function accountDestination(account?: Pick<AccountSummary, 'broker' | 'kiwoom_mock'> | null): OrderDestination | null {
  if (account?.broker === 'toss') return 'toss_live'
  if (account?.broker === 'kiwoom' && typeof account.kiwoom_mock === 'boolean') {
    return account.kiwoom_mock ? 'kiwoom_mock' : 'kiwoom_live'
  }
  return null
}

export function destinationLabel(destination: unknown) {
  switch (destination) {
    case 'toss_live': return '토스증권 실거래'
    case 'kiwoom_live': return '키움 실거래'
    case 'kiwoom_mock': return '키움 모의투자'
    default: return null
  }
}

export function remainingShares(order: Order): number | null {
  if (!['OPEN', 'PENDING', 'ACCEPTED', 'PARTIAL', 'PARTIAL_FILLED', 'PARTIALLY_FILLED'].includes(order.status)
    || !Number.isSafeInteger(order.quantity) || order.quantity <= 0) return null
  const execution = order.execution?.filledQuantity
  if (execution != null && order.filledQuantity != null && execution !== order.filledQuantity) return null
  const filled = execution ?? order.filledQuantity ?? 0
  if (!Number.isSafeInteger(filled) || filled < 0 || filled >= order.quantity
    || (order.status.startsWith('PARTIAL') && filled === 0)) return null
  return order.quantity - filled
}

export function orderBudget(cash: number | null, status: TradingStatus | null, market: Market) {
  if (cash === null || !Number.isFinite(cash) || cash < 0 || !status?.limits) return null
  const cap = market === 'KR' ? status.limits.max_order_krw : status.limits.max_order_usd
  return cap > 0 && Number.isFinite(cap) ? Math.min(cash, cap) : null
}

export function orderRequestKey(request: OrderRequest) {
  return JSON.stringify([request.market, request.symbol, request.side, request.order_type,
    request.quantity, request.price, request.time_in_force ?? 'DAY', !!request.confirm_high_value])
}

export function validateTicket(r: OrderRequest) {
  return validSymbol(r.market, r.symbol) && Number.isSafeInteger(r.quantity) && r.quantity > 0
    && (r.order_type === 'MARKET' || (r.price != null && Number.isFinite(r.price) && r.price > 0))
}

export function checkPreview(r: OrderRequest, preview: OrderPreview, now = Date.now()) {
  const { payload, checks } = preview
  if (!destinationLabel(preview.destination) || !previewAlive(preview, now) || !validateTicket(r) || preview.market !== r.market || !/^[a-f0-9]{32}$/.test(payload?.clientOrderId)
    || payload.symbol !== r.symbol || payload.side !== r.side || payload.orderType !== r.order_type
    || payload.timeInForce !== (r.time_in_force ?? 'DAY') || Number(payload.quantity) !== r.quantity
    || checks?.currency !== (r.market === 'KR' ? 'KRW' : 'USD') || !Number.isFinite(checks.estimated_value)
    || checks.estimated_value <= 0 || !Number.isFinite(checks.current_price) || checks.current_price <= 0
    || !Array.isArray(preview.warnings) || preview.warnings.some(w => typeof w !== 'string')) return false
  const price = r.order_type === 'LIMIT' ? Number(payload.price) : checks.current_price
  if (!Number.isFinite(price) || price <= 0) return false
  if (r.order_type === 'LIMIT') {
    if (price !== checks.price || !r.price) return false
    if (price !== roundQuote(r.market, r.price, r.side === 'BUY' ? 'floor' : 'ceil')) return false
  }
  return Math.abs(checks.estimated_value - r.quantity * price) <= Math.max(1e-7, checks.estimated_value * 1e-12)
}

export function requestedOrder(r: OrderRequest, preview: OrderPreview | null, status: TradingStatus | null, now = Date.now()): OrderRequest | null {
  if (!preview || !checkPreview(r, preview, now) || !status || !isUnlocked(status, now)) return null
  if (!Number.isSafeInteger(status.today_orders) || status.today_orders < 0 || !(status.today_orders < status.limits?.max_orders_per_day)) return null
  const value = preview.checks.estimated_value
  if (orderBudget(value, status, r.market) !== value) return null
  return { ...r, preview_token: preview.preview_token, dry_run: false }
}
