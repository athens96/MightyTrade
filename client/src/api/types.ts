export type Market = 'KR' | 'US'
export type Interval = '1m' | '5m' | '15m' | '1h' | '1d' | '1w'

export interface User {
  id: string
  email: string
  name: string
  picture?: string
  otp_enabled: boolean
  status: 'pending' | 'approved' | 'rejected'
  role: 'admin' | 'user'
}

export interface Candle {
  time: number
  open: number
  high: number
  low: number
  close: number
  volume: number
}

export interface Quote {
  /** Source and local receipt time, populated by the market cache. */
  provider?: string
  receivedAt?: number
  /** Absolute event timestamp, absent when the feed reports receipt time only. */
  reported_time?: number
  market: Market
  symbol: string
  name?: string
  price: number
  change: number
  change_pct: number
  currency: string
  time: number
  open?: number
  high?: number
  low?: number
  prev_close?: number
}

export interface WatchItem {
  market: Market
  symbol: string
  name: string
}

export interface Instrument {
  market: Market
  symbol: string
  name: string
  exchange: string
  english_name: string
}

export type WatchQuote = { symbol: string; error?: string } & Partial<Omit<Quote, 'symbol'>>
