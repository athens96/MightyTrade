import type { OcoRequest, OcoResponse } from '../api/account'
import type { Market } from '../api/types'
import { validSymbol } from './marketDesk'
import { exchangeDay } from './marketStream'
import { previewAlive, roundQuote } from './orderGuard'

export function localExpiry(market: Market, days: number, now = Date.now()) {
  const date = new Date(exchangeDay(market, now) + 'T00:00:00Z')
  date.setUTCDate(date.getUTCDate() + days)
  return date.toISOString().slice(0, 10)
}

export function checkOco(r: OcoRequest, response: OcoResponse, now = Date.now()) {
  const { payload: p, checks: c } = response
  if (!previewAlive(response, now) || !validSymbol(r.market, r.symbol) || !Number.isSafeInteger(r.quantity)
    || r.quantity <= 0 || !p || p.type !== 'OCO' || p.orderType !== 'LIMIT' || p.symbol !== r.symbol
    || !/^[a-f0-9]{32}$/.test(p.clientOrderId) || !c || p.expireDate !== r.expire_date
    || p.expireDate < localExpiry(r.market, 0, now) || p.expireDate > localExpiry(r.market, 365, now)
    || p.first?.orderSide !== 'SELL' || p.second?.orderSide !== 'SELL' || Number(p.quantity) !== r.quantity
    || !Number.isFinite(c.sellable_quantity) || c.sellable_quantity < r.quantity
    || !Number.isFinite(c.take_profit_pct) || !Number.isFinite(c.stop_loss_pct)) return false
  const tp = Number(p.first.triggerPrice), tpPrice = Number(p.first.orderPrice)
  const sl = Number(p.second.triggerPrice), slPrice = Number(p.second.orderPrice)
  return [tp, tpPrice, sl, slPrice, c.current_price, c.order_value].every(n => Number.isFinite(n) && n > 0)
    && tp > c.current_price && c.current_price > sl && slPrice <= sl
    && tp === roundQuote(r.market, r.take_profit.trigger) && tpPrice === roundQuote(r.market, r.take_profit.price)
    && sl === roundQuote(r.market, r.stop_loss.trigger) && slPrice === roundQuote(r.market, r.stop_loss.price, 'floor')
    && Math.abs(c.order_value - r.quantity * c.current_price) <= Math.max(1e-7, c.order_value * 1e-12)
}

export function ocoRequest(r: OcoRequest, preview: OcoResponse | null, confirmed: boolean, otp: string, now = Date.now()): OcoRequest | null {
  if (!confirmed || !/^\d{6}$/.test(otp) || !preview || !checkOco(r, preview, now)) return null
  return { ...r, dry_run: false, preview_token: preview.preview_token, otp_code: otp }
}
