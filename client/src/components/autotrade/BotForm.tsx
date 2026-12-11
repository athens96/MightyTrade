import { useEffect, useState, type FormEvent } from 'react'
import {
  autotradeApi,
  type Bot,
  type BotCategory,
  type BotInput,
  type DcaCadence,
  type ExtractMode,
  type ExtractorMeta,
  type ExtractorPreviewResponse,
  type RotationCadence,
  type ScalpSource,
} from '../../api/autotrade'
import { brokerApi, type KiwoomConditionItem } from '../../api/broker'
import { marketApi } from '../../api/market'
import { quantApi, type MarketTimingMode, type PortfolioAsset, type PortfolioModelMeta, type PortfolioRole, type RebalanceMode, type RoiStep, type SavedCustomStrategy, type ScreenerPresetMeta, type ScreenerUniverseMeta, type StrategyMeta } from '../../api/quant'
import type { Market, WatchItem } from '../../api/types'
import { priceFormatter } from '../chart/format'
import {
  diagnoseGuardConfig,
  formatMinutesKorean,
  GUARD_PRESETS,
  normalizeRoiSteps,
  ROI_PRESETS,
} from '../../lib/botProtections'
import { getParamHint } from '../../lib/paramHints'
import { parseCustomSymbols } from '../../lib/customSymbols'
import { StrategyGuideBox } from '../GuideBox'
import CustomSymbolPicker from './CustomSymbolPicker'

const ROLE_LABELS: Record<PortfolioRole, string> = {
  offensive: '공격',
  defensive: '방어',
  canary: '감시병',
  core: '고정',
}

interface Props {
  strategies: StrategyMeta[]
  portfolioModels: PortfolioModelMeta[]
  initial?: Partial<BotInput> & { id?: string; category?: BotCategory }
  bot?: Bot
  onSubmit: (b: BotInput) => Promise<void>
  onClose: () => void
}

const REBAL_OPTIONS: { id: RebalanceMode; label: string }[] = [
  { id: 'monthly', label: '매월 초' },
  { id: 'quarterly', label: '분기 초' },
  { id: 'yearly', label: '매년 초' },
  { id: 'drift', label: '비중 편차 이탈 시' },
]

export default function BotForm({ strategies, portfolioModels, initial, bot, onSubmit, onClose }: Props) {
  const initialCat: BotCategory =
    bot?.category ??
    (initial?.kind === 'scalp'
      ? 'scalp'
      : initial?.kind === 'webhook'
        ? 'webhook'
        : initial?.kind === 'dca'
          ? 'dca'
          : initial?.kind === 'rotation'
            ? 'rotation'
            : initial?.kind === 'rebalance'
              ? 'rebalance'
              : initial?.category ?? strategies.find((s) => s.id === initial?.strategy)?.category ?? 'swing')

  const [category, setCategory] = useState<BotCategory>(initialCat)
  const [daytradeMode, setDaytradeMode] = useState<'single' | 'multi'>(
    bot?.kind === 'multi_daytrade' || initial?.kind === 'multi_daytrade' ? 'multi' : 'single',
  )
  const [market, setMarket] = useState<Market>(initial?.market ?? (initialCat === 'rebalance' ? 'US' : 'KR'))
  const [symbol, setSymbol] = useState(initial?.symbol ?? '')
  const [strategy, setStrategy] = useState(
    initial?.strategy ?? strategies.find((s) => s.category === (initialCat === 'daytrade' ? 'daytrade' : 'swing'))?.id ?? strategies[0]?.id ?? '',
  )
  const [modelId, setModelId] = useState(initial?.model ?? portfolioModels[0]?.id ?? 'all_weather')
  const [rebalance, setRebalance] = useState<RebalanceMode>(
    (initial?.kind === 'rebalance' ? (initial?.rebalance as RebalanceMode | undefined) : undefined) ??
      portfolioModels.find((m) => m.id === (initial?.model ?? 'all_weather'))?.default_rebalance ??
      'monthly',
  )
  const [driftPct, setDriftPct] = useState(initial?.drift_pct ?? bot?.drift_pct ?? 5)
  const [buyOnly, setBuyOnly] = useState(initial?.buy_only ?? bot?.buy_only ?? false)
  const [dcaCadence, setDcaCadence] = useState<DcaCadence>((initial?.kind === 'dca' ? (initial?.rebalance as DcaCadence) : undefined) ?? (bot?.kind === 'dca' ? (bot?.rebalance as DcaCadence) : undefined) ?? 'weekly')
  const [dcaWeekday, setDcaWeekday] = useState(initial?.weekday ?? bot?.weekday ?? 0)
  const [dcaBaseAmt, setDcaBaseAmt] = useState(initial?.base_amount ?? bot?.base_amount ?? (market === 'KR' ? 100_000 : 100))
  const [dcaSmart, setDcaSmart] = useState(initial?.smart_scale ?? bot?.smart_scale ?? true)
  const [dcaDipMult, setDcaDipMult] = useState(initial?.dip_mult ?? bot?.dip_mult ?? 1.5)
  const [dcaPeakMult, setDcaPeakMult] = useState(initial?.peak_mult ?? bot?.peak_mult ?? 0.5)
  const [assets, setAssets] = useState<PortfolioAsset[]>(
    initial?.assets ?? portfolioModels.find((m) => m.id === (initial?.model ?? 'all_weather'))?.presets[initial?.market ?? 'US'] ?? [],
  )
  const [params, setParams] = useState<Record<string, number>>(initial?.params ?? {})
  const [stopLossPct, setStopLossPct] = useState(initial?.risk?.stop_loss_pct ?? bot?.risk?.stop_loss_pct ?? 0)
  const [takeProfitPct, setTakeProfitPct] = useState(initial?.risk?.take_profit_pct ?? bot?.risk?.take_profit_pct ?? 0)
  const [trailingStopPct, setTrailingStopPct] = useState(initial?.risk?.trailing_stop_pct ?? bot?.risk?.trailing_stop_pct ?? 0)
  const [roiTable, setRoiTable] = useState<RoiStep[]>(initial?.risk?.roi_table ?? bot?.risk?.roi_table ?? [])
  const [maxDdPct, setMaxDdPct] = useState(initial?.guard?.max_drawdown_pct ?? bot?.guard?.max_drawdown_pct ?? 0)
  const [maxLossStreak, setMaxLossStreak] = useState(initial?.guard?.max_consecutive_losses ?? bot?.guard?.max_consecutive_losses ?? 0)
  const [cooldownDays, setCooldownDays] = useState(initial?.guard?.cooldown_days ?? bot?.guard?.cooldown_days ?? 0)
  const [dailyLossPct, setDailyLossPct] = useState(initial?.guard?.daily_loss_limit_pct ?? bot?.guard?.daily_loss_limit_pct ?? 0)
  const [avoidEarningsDays, setAvoidEarningsDays] = useState(initial?.guard?.avoid_earnings_days ?? bot?.guard?.avoid_earnings_days ?? 0)
  const [slWindowHours, setSlWindowHours] = useState(initial?.guard?.stoploss_window_hours ?? bot?.guard?.stoploss_window_hours ?? 0)
  const [slLimitCount, setSlLimitCount] = useState(initial?.guard?.stoploss_limit_count ?? bot?.guard?.stoploss_limit_count ?? 0)
  const [slLockHours, setSlLockHours] = useState(initial?.guard?.stoploss_lock_hours ?? bot?.guard?.stoploss_lock_hours ?? 0)
  const [symCooldownHours, setSymCooldownHours] = useState(initial?.guard?.symbol_cooldown_hours ?? bot?.guard?.symbol_cooldown_hours ?? 0)
  const [lpMinTrades, setLpMinTrades] = useState(initial?.guard?.low_profit_min_trades ?? bot?.guard?.low_profit_min_trades ?? 0)
  const [lpMinPct, setLpMinPct] = useState(initial?.guard?.low_profit_min_pct ?? bot?.guard?.low_profit_min_pct ?? 0)
  const [lpLockHours, setLpLockHours] = useState(initial?.guard?.low_profit_lock_hours ?? bot?.guard?.low_profit_lock_hours ?? 0)
  const [mtMode, setMtMode] = useState<MarketTimingMode>(initial?.market_timing?.mode ?? bot?.market_timing?.mode ?? 'off')
  const [mtBench, setMtBench] = useState(initial?.market_timing?.benchmark ?? bot?.market_timing?.benchmark ?? '')
  const [rotPresets, setRotPresets] = useState<ScreenerPresetMeta[]>([])
  const [rotUniverses, setRotUniverses] = useState<Record<Market, ScreenerUniverseMeta[]>>({ KR: [], US: [] })
  const [rotPreset, setRotPreset] = useState(initial?.preset ?? bot?.preset ?? 'momentum_quality')
  const [rotUniverse, setRotUniverse] = useState(initial?.universe ?? bot?.universe ?? (market === 'KR' ? 'kr_all_150' : 'us_sp100'))
  const [rotCustom, setRotCustom] = useState(
    Array.isArray(initial?.custom_symbols) ? initial.custom_symbols.join(', ') : (typeof initial?.custom_symbols === 'string' ? initial.custom_symbols : (bot?.custom_symbols?.join(', ') ?? '')),
  )
  const [rotTopN, setRotTopN] = useState(initial?.top_n ?? bot?.top_n ?? 5)
  const [rotBuffer, setRotBuffer] = useState(initial?.hold_buffer ?? bot?.hold_buffer ?? 10)
  const [rotCadence, setRotCadence] = useState<RotationCadence>((initial?.rebalance as RotationCadence) ?? (bot?.rebalance as RotationCadence) ?? 'weekly')
  const [scalpSource, setScalpSource] = useState<ScalpSource>(
    initial?.source ?? bot?.source ?? ((initial?.market ?? 'KR') === 'KR' ? 'kiwoom_condition' : 'watchlist'),
  )
  const [scalpCondSeq, setScalpCondSeq] = useState(initial?.condition_seq ?? bot?.condition_seq ?? '')
  const [scalpCondName, setScalpCondName] = useState(initial?.condition_name ?? bot?.condition_name ?? '')
  const [scalpCustom, setScalpCustom] = useState(
    Array.isArray(initial?.custom_symbols)
      ? initial.custom_symbols.join(', ')
      : typeof initial?.custom_symbols === 'string'
        ? initial.custom_symbols
        : bot?.custom_symbols?.join(', ') ?? '',
  )
  const [scalpMinStrength, setScalpMinStrength] = useState(initial?.min_strength ?? bot?.min_strength ?? 120)
  const [scalpMinGain, setScalpMinGain] = useState(initial?.min_gain_pct ?? bot?.min_gain_pct ?? 1.0)
  const [scalpMaxGain, setScalpMaxGain] = useState(initial?.max_gain_pct ?? bot?.max_gain_pct ?? 22.0)
  const [scalpAboveVwap, setScalpAboveVwap] = useState(initial?.above_vwap ?? bot?.above_vwap ?? true)
  const [scalpTp, setScalpTp] = useState(initial?.take_profit_pct ?? bot?.take_profit_pct ?? 2.0)
  const [scalpSl, setScalpSl] = useState(initial?.stop_loss_pct ?? bot?.stop_loss_pct ?? 1.0)
  const [scalpTrail, setScalpTrail] = useState(initial?.trailing_stop_pct ?? bot?.trailing_stop_pct ?? 0.8)
  const [scalpMaxPos, setScalpMaxPos] = useState(initial?.max_positions ?? bot?.max_positions ?? 1)
  const [scalpMaxTrades, setScalpMaxTrades] = useState(initial?.max_trades_per_day ?? bot?.max_trades_per_day ?? 5)
  const [scalpWindowMins, setScalpWindowMins] = useState(initial?.entry_window_mins ?? bot?.entry_window_mins ?? 90)
  const [kwConditions, setKwConditions] = useState<KiwoomConditionItem[]>([])
  const [kwCondLoading, setKwCondLoading] = useState(false)
  const [kwCondErr, setKwCondErr] = useState('')
  const [customStrategies, setCustomStrategies] = useState<SavedCustomStrategy[]>([])
  const [extractors, setExtractors] = useState<ExtractorMeta[]>([])
  const [extUniverses, setExtUniverses] = useState<Record<Market, ScreenerUniverseMeta[]>>({ KR: [], US: [] })
  const [dtExtractor, setDtExtractor] = useState(initial?.extractor ?? bot?.extractor ?? 'volume_surge')
  const [dtUniverse, setDtUniverse] = useState(
    initial?.universe ?? bot?.universe ?? ((initial?.market ?? 'KR') === 'KR' ? 'kr_all_150' : 'us_nasdaq_50'),
  )
  const [dtCustom, setDtCustom] = useState(
    Array.isArray(initial?.custom_symbols)
      ? initial.custom_symbols.join(', ')
      : typeof initial?.custom_symbols === 'string'
        ? initial.custom_symbols
        : bot?.custom_symbols?.join(', ') ?? '',
  )
  const [dtScanLimit, setDtScanLimit] = useState(initial?.scan_limit ?? bot?.scan_limit ?? 6)
  const [dtMaxPos, setDtMaxPos] = useState(initial?.max_positions ?? bot?.max_positions ?? 2)
  const [dtMaxTrades, setDtMaxTrades] = useState(initial?.max_trades_per_day ?? bot?.max_trades_per_day ?? 8)
  const [useNoiseK, setUseNoiseK] = useState(initial?.use_noise_k ?? bot?.use_noise_k ?? false)
  const [extractMode, setExtractMode] = useState<ExtractMode>(
    initial?.extract_mode ?? bot?.extract_mode ?? ((initial?.strategy ?? bot?.strategy) === 'vol_breakout' ? 'daily' : 'intraday'),
  )
  const [lockedSymbols, setLockedSymbols] = useState<string[]>(initial?.locked_symbols ?? bot?.locked_symbols ?? [])
  const [extPreview, setExtPreview] = useState<ExtractorPreviewResponse | null>(null)
  const [extPreviewBusy, setExtPreviewBusy] = useState(false)
  const [extPreviewErr, setExtPreviewErr] = useState('')
  const [pickedNames, setPickedNames] = useState<Record<string, string>>(
    () => ({ ...(bot?.symbol_names ?? {}), ...(initial?.symbol_names ?? {}) }),
  )
  const rememberPickedName = (sym: string, nm: string) => {
    const key = sym.trim().toUpperCase()
    const clean = nm.trim()
    if (!key || !clean || clean === key) return
    setPickedNames((prev) => (prev[key] === clean ? prev : { ...prev, [key]: clean }))
  }
  const [capital, setCapital] = useState(initial?.capital ?? (market === 'KR' ? 1_000_000 : 1_000))
  const [name, setName] = useState(initial?.name ?? '')
  const [watch, setWatch] = useState<WatchItem[]>([])
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)

  const holding = !!bot && (
    bot.kind === 'rebalance' || bot.kind === 'rotation' || bot.kind === 'scalp' || bot.kind === 'multi_daytrade'
      ? Object.values(bot.state.positions ?? {}).some((p) => p.qty > 0)
      : bot.state.position.qty > 0
  )

  useEffect(() => {
    marketApi.watchlist().then((r) => setWatch(r.items)).catch(() => undefined)
    quantApi.screenerPresets().then((r) => {
      setRotPresets(r.presets)
      setRotUniverses(r.universes)
    }).catch(() => undefined)
    autotradeApi.extractors().then((r) => {
      setExtractors(r.extractors)
      setExtUniverses(r.universes)
    }).catch(() => undefined)
  }, [])

  const isRebal = category === 'rebalance'
  const isRot = category === 'rotation'
  const isDca = category === 'dca'
  const isWebhook = category === 'webhook'
  const isScalp = category === 'scalp'
  const isMultiDt = category === 'daytrade' && daytradeMode === 'multi'
  const activeExtMeta = extractors.find((e) => e.id === dtExtractor)
  const scalpAlgoExtractors = extractors.filter((e) => e.kind === 'algorithmic' || e.kind === 'watchlist')
  const activeScalpExtMeta = extractors.find((e) => e.id === dtExtractor)

  const runExtractorPreview = async (
    forScalp = false,
    overrides?: { extractor?: string; universe?: string; limit?: number; lockResult?: boolean },
  ) => {
    setExtPreviewBusy(true)
    setExtPreviewErr('')
    try {
      const extId = overrides?.extractor ?? dtExtractor
      const uniId = overrides?.universe ?? dtUniverse
      const customRaw = forScalp ? scalpCustom : dtCustom
      const lim = overrides?.limit ?? (forScalp ? 5 : dtScanLimit)
      const r = await autotradeApi.previewExtractor({
        market,
        extractor: extId,
        universe: uniId,
        custom_symbols: customRaw,
        condition_seq: scalpCondSeq || undefined,
        limit: lim,
      })
      setExtPreview(r)
      for (const it of r.items) {
        if (it.name && it.name !== it.symbol) rememberPickedName(it.symbol, it.name)
      }
      if (!forScalp && (overrides?.lockResult || extractMode === 'once') && extId !== 'custom_list') {
        setLockedSymbols(r.items.map((it) => it.symbol))
      }
    } catch (e) {
      setExtPreviewErr((e as Error).message)
    } finally {
      setExtPreviewBusy(false)
    }
  }

  const loadKiwoomConditions = async () => {
    setKwCondLoading(true)
    setKwCondErr('')
    try {
      const r = await brokerApi.kiwoomConditions()
      setKwConditions(r.items)
      if (!scalpCondSeq && r.items.length > 0) {
        setScalpCondSeq(r.items[0].seq)
        setScalpCondName(r.items[0].name)
      }
    } catch (e) {
      setKwCondErr((e as Error).message)
    } finally {
      setKwCondLoading(false)
    }
  }

  useEffect(() => {
    const needsKw =
      (isScalp && scalpSource === 'kiwoom_condition') ||
      (isMultiDt && dtExtractor === 'kiwoom_condition')
    if (needsKw && market === 'KR' && kwConditions.length === 0 && !kwCondLoading) {
      void loadKiwoomConditions()
    }
  }, [isScalp, scalpSource, isMultiDt, dtExtractor, market])
  useEffect(() => {
    quantApi
      .customStrategies()
      .then((r) => setCustomStrategies(r.items))
      .catch(() => undefined)
  }, [])
  const isCustomStrat = category === 'swing' && strategy.startsWith('custom:')
  const customStratRec = isCustomStrat ? customStrategies.find((c) => c.strategy_id === strategy) : undefined
  const catStrategies = strategies.filter((s) => s.category === (category === 'daytrade' ? 'daytrade' : 'swing'))
  const meta = isCustomStrat ? undefined : (catStrategies.find((s) => s.id === strategy) ?? catStrategies[0])
  const pModel = portfolioModels.find((m) => m.id === modelId) ?? portfolioModels[0]
  const value = (k: string, d: number) => params[k] ?? d

  const switchCategory = (next: BotCategory) => {
    setCategory(next)
    setParams({})
    if (next === 'rebalance') {
      const m = portfolioModels.find((x) => x.id === modelId) ?? portfolioModels[0]
      if (m) {
        setModelId(m.id)
        setRebalance(m.default_rebalance)
        setAssets(m.presets[market] ?? [])
      }
    } else {
      const first = strategies.find((s) => s.category === next)
      if (first) setStrategy(first.id)
    }
  }

  const switchMarket = (nextMarket: Market) => {
    setMarket(nextMarket)
    setExtPreview(null)
    setLockedSymbols([])
    if (!bot) {
      setCapital(nextMarket === 'KR' ? 1_000_000 : 1_000)
      setDcaBaseAmt(nextMarket === 'KR' ? 100_000 : 100)
    }
    if (isRebal && pModel && !holding) setAssets(pModel.presets[nextMarket] ?? [])
    if (!holding) {
      setRotUniverse(nextMarket === 'KR' ? 'kr_all_150' : 'us_sp100')
      setDtUniverse(nextMarket === 'KR' ? 'kr_all_150' : 'us_nasdaq_50')
      if (nextMarket !== 'KR' && rotPreset === 'smart_money') setRotPreset('momentum_quality')
      if (nextMarket !== 'KR' && scalpSource === 'kiwoom_condition') setScalpSource('extractor')
      if (nextMarket !== 'KR' && (dtExtractor === 'kiwoom_condition' || dtExtractor === 'smart_money_surge')) {
        setDtExtractor('volume_surge')
      }
    }
  }

  const switchModel = (nextId: string) => {
    setModelId(nextId)
    setParams({})
    const m = portfolioModels.find((x) => x.id === nextId)
    if (m) {
      setRebalance(m.default_rebalance)
      setAssets(m.presets[market] ?? [])
    }
  }

  const submit = async (e: FormEvent) => {
    e.preventDefault()
    setBusy(true)
    setError('')
    const guard = {
      max_drawdown_pct: maxDdPct || 0,
      max_consecutive_losses: maxLossStreak || 0,
      cooldown_days: cooldownDays || 0,
      daily_loss_limit_pct: dailyLossPct || 0,
      avoid_earnings_days: avoidEarningsDays || 0,
      stoploss_window_hours: slWindowHours || 0,
      stoploss_limit_count: slLimitCount || 0,
      stoploss_lock_hours: slLockHours || 0,
      symbol_cooldown_hours: symCooldownHours || 0,
      low_profit_min_trades: lpMinTrades || 0,
      low_profit_min_pct: lpMinPct || 0,
      low_profit_lock_hours: lpLockHours || 0,
    }
    const cleanRoi = normalizeRoiSteps(roiTable)
    try {
      if (isScalp) {
        await onSubmit({
          kind: 'scalp',
          name: name || undefined,
          market,
          source: scalpSource,
          extractor: scalpSource === 'extractor' ? dtExtractor : undefined,
          universe: scalpSource === 'extractor' ? dtUniverse : undefined,
          condition_seq: scalpSource === 'kiwoom_condition' ? scalpCondSeq : undefined,
          condition_name: scalpSource === 'kiwoom_condition' ? scalpCondName : undefined,
          custom_symbols:
            scalpSource === 'watchlist' || (scalpSource === 'extractor' && dtUniverse === 'custom')
              ? scalpCustom
              : undefined,
          min_strength: scalpMinStrength,
          min_gain_pct: scalpMinGain,
          max_gain_pct: scalpMaxGain,
          above_vwap: scalpAboveVwap,
          take_profit_pct: scalpTp,
          stop_loss_pct: scalpSl,
          trailing_stop_pct: scalpTrail,
          max_positions: scalpMaxPos,
          max_trades_per_day: scalpMaxTrades,
          entry_window_mins: scalpWindowMins,
          guard,
          market_timing: {
            mode: mtMode,
            benchmark: mtBench || (market === 'KR' ? '069500' : 'SPY'),
            ma_short: 20,
            ma_long: 60,
          },
          capital,
        })
      } else if (isMultiDt) {
        if (!meta) return
        const full = Object.fromEntries(meta.params.map((p) => [p.key, value(p.key, p.default)]))
        const symNames: Record<string, string> = { ...pickedNames }
        for (const w of watch) {
          if (w.market === market && w.name && w.name !== w.symbol) symNames[w.symbol.toUpperCase()] = w.name
        }
        for (const it of extPreview?.items ?? []) {
          if (it.name && it.name !== it.symbol) symNames[it.symbol.toUpperCase()] = it.name
        }
        await onSubmit({
          kind: 'multi_daytrade',
          name: name || undefined,
          market,
          strategy: meta.id,
          use_noise_k: meta.id === 'vol_breakout' ? useNoiseK : undefined,
          extract_mode: dtExtractor === 'custom_list' ? undefined : extractMode,
          locked_symbols:
            dtExtractor === 'custom_list'
              ? undefined
              : extractMode === 'once'
                ? lockedSymbols
                : [],
          symbol_names: Object.keys(symNames).length > 0 ? symNames : undefined,
          params: full,
          extractor: dtExtractor,
          universe: dtUniverse,
          custom_symbols:
            dtExtractor === 'custom_list' || (activeExtMeta?.uses_universe && dtUniverse === 'custom')
              ? dtCustom
              : undefined,
          condition_seq: dtExtractor === 'kiwoom_condition' ? scalpCondSeq : undefined,
          condition_name: dtExtractor === 'kiwoom_condition' ? scalpCondName : undefined,
          scan_limit: dtScanLimit,
          max_positions: dtMaxPos,
          max_trades_per_day: dtMaxTrades,
          risk: {
            stop_loss_pct: stopLossPct || 0,
            take_profit_pct: takeProfitPct || 0,
            trailing_stop_pct: trailingStopPct || 0,
            roi_table: cleanRoi,
          },
          guard,
          market_timing: {
            mode: mtMode,
            benchmark: mtBench || (market === 'KR' ? '069500' : 'SPY'),
            ma_short: 20,
            ma_long: 60,
          },
          capital,
        })
      } else if (isRot) {
        await onSubmit({
          kind: 'rotation',
          name: name || undefined,
          market,
          preset: rotPreset,
          universe: rotUniverse,
          custom_symbols: rotUniverse === 'custom' ? rotCustom : undefined,
          top_n: rotTopN,
          hold_buffer: Math.max(rotTopN, rotBuffer),
          rebalance: rotCadence,
          guard,
          market_timing: {
            mode: mtMode,
            benchmark: mtBench || (market === 'KR' ? '069500' : 'SPY'),
            ma_short: 20,
            ma_long: 60,
          },
          capital,
        })
      } else if (isWebhook) {
        await onSubmit({
          kind: 'webhook',
          name: name || undefined,
          market,
          symbol: symbol.trim().toUpperCase(),
          risk: {
            stop_loss_pct: stopLossPct || 0,
            take_profit_pct: takeProfitPct || 0,
            trailing_stop_pct: trailingStopPct || 0,
            roi_table: cleanRoi,
          },
          guard,
          capital,
        })
      } else if (isDca) {
        await onSubmit({
          kind: 'dca',
          name: name || undefined,
          market,
          symbol: symbol.trim().toUpperCase(),
          rebalance: dcaCadence,
          weekday: dcaWeekday,
          base_amount: dcaBaseAmt,
          smart_scale: dcaSmart,
          dip_mult: dcaDipMult,
          peak_mult: dcaPeakMult,
          guard,
          market_timing: {
            mode: mtMode,
            benchmark: mtBench || (market === 'KR' ? '069500' : 'SPY'),
            ma_short: 20,
            ma_long: 60,
          },
          capital,
        })
      } else if (isRebal) {
        if (!pModel) return
        const full = Object.fromEntries(pModel.params.map((p) => [p.key, value(p.key, p.default)]))
        await onSubmit({
          kind: 'rebalance',
          name: name || undefined,
          market,
          model: pModel.id,
          assets,
          rebalance,
          drift_pct: driftPct,
          buy_only: buyOnly,
          params: full,
          guard,
          capital,
        })
      } else {
        if (!isCustomStrat && !meta) return
        const full = isCustomStrat
          ? {}
          : Object.fromEntries(meta!.params.map((p) => [p.key, value(p.key, p.default)]))
        await onSubmit({
          kind: 'single',
          name: name || undefined,
          market,
          symbol: symbol.trim().toUpperCase(),
          strategy: isCustomStrat ? strategy : meta!.id,
          params: full,
          risk: {
            stop_loss_pct: stopLossPct || 0,
            take_profit_pct: takeProfitPct || 0,
            trailing_stop_pct: trailingStopPct || 0,
            roi_table: cleanRoi,
          },
          guard,
          market_timing: {
            mode: mtMode,
            benchmark: mtBench || (market === 'KR' ? '069500' : 'SPY'),
            ma_short: 20,
            ma_long: 60,
          },
          capital,
        })
      }
      onClose()
    } catch (err) {
      setError((err as Error).message)
    } finally {
      setBusy(false)
    }
  }

  const canSubmit = isScalp
    ? (scalpSource === 'kiwoom_condition'
      ? !!scalpCondSeq.trim()
      : scalpSource === 'extractor'
        ? (dtUniverse !== 'custom' || parseCustomSymbols(scalpCustom, 15).length >= 2)
        : parseCustomSymbols(scalpCustom, 15).length >= 1)
    : isMultiDt
      ? (dtExtractor === 'kiwoom_condition'
        ? !!scalpCondSeq.trim()
        : dtExtractor === 'custom_list' || (activeExtMeta?.uses_universe && dtUniverse === 'custom')
          ? parseCustomSymbols(dtCustom, 20).length >= 2
          : true)
      : isRot
        ? (rotUniverse !== 'custom' || parseCustomSymbols(rotCustom, 20).length >= 2)
        : isRebal
          ? assets.length >= 2 && assets.every((a) => a.symbol.trim())
          : !!symbol.trim()

  return (
    <div className="modal-backdrop" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <form className="modal" onSubmit={submit}>
        <h3>{bot ? '봇 설정 변경' : '새 자동매매 봇'}</h3>
        <p className="muted small">새 봇은 <b>모의 모드·꺼진 상태</b>로 만들어집니다. 퀀트 랩에서 검증한 이론·설정을 쓰는 걸 권장합니다.</p>

        {!bot && (
          <div className="tabs bot-cat-tabs" style={{ marginBottom: 12 }}>
            {([
              ['swing', '스윙봇 (일봉)', '하루 한 번 일봉 종가를 보고 며칠~몇 주 추세를 타는 스윙 매매 봇입니다'],
              ['daytrade', '단타봇 (실전·분봉)', 'VWAP 첫 눌림목·당일고가 고가놀이·양전 돌파·주도주 종가베팅 등 실전 단타 봇입니다'],
              ['scalp', '⚡ 스캘핑 봇 (조건·체결강도)', '키움 영웅문 조건검색식이나 주도주 목록에서 실시간 체결강도·호가 스프레드·VWAP을 확인해 초단타 매매하는 고수형 스캘핑 봇입니다'],
              ['rebalance', '리밸런싱 봇', '여러 주식·채권·금 ETF를 담아 매월·분기마다 목표 비중을 자동으로 맞춰주는 포트폴리오 봇입니다'],
              ['rotation', '순환매 봇', '매주·매월 퀀트 종목발굴 상위 N종목을 자동으로 뽑아 순위 밖 종목만 교체해 주는 랭킹 봇입니다'],
              ['dca', '적립식 봇 (모으기)', '매주·매월 꾸준히 모으되 차트 세일 구간엔 더 사고 과열 구간엔 덜 사서 평균단가를 낮추는 스마트 적립 봇입니다'],
              ['webhook', '웹훅 봇 (TradingView)', '트레이딩뷰(TradingView) 등 외부 차트 알림(Webhook) 신호를 받아 즉시 모의·반자동·실거래 주문을 실행하는 봇입니다'],
            ] as [BotCategory, string, string][]).map(([id, label, tip]) => (
              <button type="button" key={id} className={category === id ? 'active' : ''} title={tip} onClick={() => switchCategory(id)}>
                {label}
              </button>
            ))}
          </div>
        )}

        {!bot && category === 'daytrade' && (
          <>
            <div className="dt-mode-switch" role="tablist" aria-label="단타 대상 방식">
              <button
                type="button"
                role="tab"
                aria-selected={daytradeMode === 'single'}
                className={daytradeMode === 'single' ? 'active' : ''}
                title="종목 1개만 정해 집중 단타를 수행합니다"
                onClick={() => { setDaytradeMode('single'); setExtPreview(null) }}
              >
                <b>🎯 단일 종목 단타</b>
                <span className="small muted">종목 1개 집중 감시</span>
              </button>
              <button
                type="button"
                role="tab"
                aria-selected={daytradeMode === 'multi'}
                className={daytradeMode === 'multi' ? 'active' : ''}
                title="여러 종목 리스트나 자동 종목 추출 로직(저노이즈 돌파·거래량 폭발·변동성·시초갭·종가베팅·과매도·쌍끌이 등)으로 후보군을 뽑아 동시에 단타를 수행합니다"
                onClick={() => { setDaytradeMode('multi'); setExtPreview(null) }}
              >
                <b>🔥 멀티 종목 단타 (리스트 · 자동 추출)</b>
                <span className="small muted">여러 종목 동시 스캔 · 10종 추출 로직</span>
              </button>
            </div>
            <div className="larry-preset-card">
              <div className="larry-preset-head">
                <b>⚡ 래리 윌리엄스 멀티 변동성 돌파 추천 세팅</b>
                <span className="small muted">
                  저노이즈 최적주 자동 추출 · 종목별 동적 노이즈 K · 상위 8종목 감시 / 최대 3종목 분산 · 손절 -3%
                </span>
              </div>
              <div className="larry-preset-actions">
                <button
                  type="button"
                  className={
                    isMultiDt && (meta?.id ?? strategy) === 'vol_breakout' && dtExtractor === 'larry_low_noise' && extractMode === 'daily'
                      ? 'active'
                      : ''
                  }
                  title="매일 장이 열리면 그날 기준 저노이즈 변동성 돌파 최적주를 하루 1회 새로 추출해 운용합니다"
                  onClick={() => {
                    setDaytradeMode('multi')
                    setStrategy('vol_breakout')
                    setParams({ k: 0.5, ma_filter: 5 })
                    setUseNoiseK(true)
                    setDtExtractor('larry_low_noise')
                    setExtractMode('daily')
                    setLockedSymbols([])
                    setDtScanLimit(8)
                    setDtMaxPos(3)
                    setDtMaxTrades(6)
                    setStopLossPct(3)
                    void runExtractorPreview(false, { extractor: 'larry_low_noise', limit: 8, lockResult: false })
                  }}
                >
                  <b>📅 매일 새로 추출로 적용</b>
                  <span className="small muted">매일 아침 새 최적주 자동 갱신</span>
                </button>
                <button
                  type="button"
                  className={
                    isMultiDt && (meta?.id ?? strategy) === 'vol_breakout' && dtExtractor === 'larry_low_noise' && extractMode === 'once'
                      ? 'active'
                      : ''
                  }
                  title="지금 처음 추출한 저노이즈 최적주 목록을 고정해 두고, 직접 바꾸기 전까지 매일 같은 종목으로만 계속 운용합니다"
                  onClick={() => {
                    setDaytradeMode('multi')
                    setStrategy('vol_breakout')
                    setParams({ k: 0.5, ma_filter: 5 })
                    setUseNoiseK(true)
                    setDtExtractor('larry_low_noise')
                    setExtractMode('once')
                    setDtScanLimit(8)
                    setDtMaxPos(3)
                    setDtMaxTrades(6)
                    setStopLossPct(3)
                    void runExtractorPreview(false, { extractor: 'larry_low_noise', limit: 8, lockResult: true })
                  }}
                >
                  <b>📌 처음 추출 종목 유지로 적용</b>
                  <span className="small muted">최초 추출 종목 고정 · 계속 운용</span>
                </button>
              </div>
            </div>
          </>
        )}

        <div className="modal-grid">
          <label title="봇이 거래할 시장(국내 KRX 또는 미국 나스닥·뉴욕)을 선택합니다 (보유 수량이 있을 때는 변경 불가)">
            <span>시장</span>
            <select
              value={market}
              disabled={holding}
              title="봇이 거래할 시장(국내 KRX 또는 미국 나스닥·뉴욕)을 선택합니다"
              onChange={(e) => switchMarket(e.target.value as Market)}
            >
              <option value="KR">국내</option>
              <option value="US">미국</option>
            </select>
          </label>

          {!isRebal && !isRot && !isScalp && !isMultiDt && (
            <>
              <label title="봇이 감시하고 매매할 종목 코드(예: 005930, AAPL)를 입력하거나 관심종목에서 고릅니다">
                <span>종목 코드</span>
                <input
                  list="bot-watch"
                  value={symbol}
                  disabled={holding}
                  title="봇이 감시하고 매매할 종목 코드(예: 005930, AAPL)를 입력하거나 관심종목에서 고릅니다"
                  onChange={(e) => setSymbol(e.target.value.toUpperCase())}
                  placeholder={market === 'KR' ? '005930' : 'AAPL'}
                />
                <datalist id="bot-watch">
                  {watch.filter((w) => w.market === market).map((w) => <option key={w.symbol} value={w.symbol}>{w.name}</option>)}
                </datalist>
              </label>
              {!isDca && !isWebhook && (
                <label title="봇이 어떤 매매 공식에 따라 자동으로 사고팔지 금융 전략을 선택합니다">
                  <span>금융 이론 전략</span>
                  <select
                    value={isCustomStrat ? strategy : (meta?.id ?? strategy)}
                    disabled={holding}
                    title="봇이 어떤 매매 공식에 따라 자동으로 사고팔지 금융 전략을 선택합니다"
                    onChange={(e) => { setStrategy(e.target.value); setParams({}) }}
                  >
                    <optgroup label="기본 금융 이론 전략">
                      {catStrategies.map((s) => (
                        <option key={s.id} value={s.id}>{s.name}{s.timeframe !== '1d' ? ` (${s.timeframe})` : ''}</option>
                      ))}
                    </optgroup>
                    {category === 'swing' && (customStrategies.length > 0 || isCustomStrat) && (
                      <optgroup label="🧩 내 커스텀 전략 (노코드)">
                        {customStrategies.map((cs) => (
                          <option key={cs.strategy_id} value={cs.strategy_id}>🧩 {cs.definition.name}</option>
                        ))}
                        {isCustomStrat && !customStratRec && (
                          <option value={strategy}>🧩 {bot?.custom_strategy_name || strategy}</option>
                        )}
                      </optgroup>
                    )}
                  </select>
                </label>
              )}
              {isDca && (
                <>
                  <label title="얼마나 자주 주식을 사 모을지 주기를 선택합니다">
                    <span>적립 주기</span>
                    <select value={dcaCadence} title="적립 주기를 선택합니다" onChange={(e) => setDcaCadence(e.target.value as DcaCadence)}>
                      <option value="daily">매일</option>
                      <option value="weekly">매주</option>
                      <option value="biweekly">격주 (2주)</option>
                      <option value="monthly">매월 초</option>
                    </select>
                  </label>
                  {(dcaCadence === 'weekly' || dcaCadence === 'biweekly') && (
                    <label title="어느 요일 아침에 적립 매수를 실행할지 선택합니다">
                      <span>적립 요일</span>
                      <select value={dcaWeekday} title="적립 매수를 실행할 요일" onChange={(e) => setDcaWeekday(Number(e.target.value))}>
                        <option value={0}>월요일</option>
                        <option value={1}>화요일</option>
                        <option value={2}>수요일</option>
                        <option value={3}>목요일</option>
                        <option value={4}>금요일</option>
                      </select>
                    </label>
                  )}
                  <label title="한 번 적립할 때 기본으로 매수할 기준 금액입니다">
                    <span>1회 기본 적립액 ({market === 'KR' ? '원' : 'USD'})</span>
                    <input type="number" min={1} value={dcaBaseAmt} title="1회 기본 적립 금액" onChange={(e) => setDcaBaseAmt(Number(e.target.value))} />
                  </label>
                  <label className="check" style={{ alignSelf: 'end' }} title="켜면 차트가 과매도(세일) 구간일 때 매수액을 늘리고, 과열 구간일 때 매수액을 줄여 평균 매입단가를 낮춥니다">
                    <input type="checkbox" checked={dcaSmart} onChange={(e) => setDcaSmart(e.target.checked)} />
                    <span>스마트 가감 적립 켜기</span>
                  </label>
                  {dcaSmart && (
                    <>
                      <label title="주가가 크게 빠진 과매도 세일 구간(RSI≤32 등)에서 평소 몇 배를 더 살지 정합니다 (기본 1.5배)">
                        <span>세일 구간 매수 배수 (x)</span>
                        <input type="number" min={1} max={3} step={0.1} value={dcaDipMult} title="과매도 세일 구간 매수 배수 (1.0~3.0)" onChange={(e) => setDcaDipMult(Number(e.target.value))} />
                      </label>
                      <label title="주가가 단기 급등해 과열된 구간(RSI≥70 등)에서 평소 몇 배로 줄여서 살지 정합니다 (기본 0.5배)">
                        <span>과열 구간 매수 배수 (x)</span>
                        <input type="number" min={0} max={1} step={0.1} value={dcaPeakMult} title="과열 구간 매수 배수 (0.0~1.0)" onChange={(e) => setDcaPeakMult(Number(e.target.value))} />
                      </label>
                    </>
                  )}
                </>
              )}
            </>
          )}

          {isMultiDt && (
            <>
              <label title="추출된 여러 종목에 동시에 적용할 단타 매매 전략을 선택합니다">
                <span>단타 매매 전략</span>
                <select
                  value={meta?.id ?? strategy}
                  disabled={holding}
                  onChange={(e) => { setStrategy(e.target.value); setParams({}) }}
                >
                  {catStrategies.map((s) => (
                    <option key={s.id} value={s.id}>{s.name}{s.timeframe !== '1d' ? ` (${s.timeframe})` : ''}</option>
                  ))}
                </select>
              </label>

              {(meta?.id ?? strategy) === 'vol_breakout' && (
                <label
                  className="check"
                  style={{ alignSelf: 'end' }}
                  title="켜면 고정 K값 대신 각 종목의 최근 20일 평균 노이즈 비율(0.25~0.85)을 종목별 K로 자동 적용합니다. 깔끔하게 추세를 타는 종목은 더 빠르게 돌파 진입하고, 위아래로 흔드는 종목은 더 확실히 돌파할 때만 진입합니다."
                >
                  <input
                    type="checkbox"
                    checked={useNoiseK}
                    onChange={(e) => setUseNoiseK(e.target.checked)}
                  />
                  <span>🎯 종목별 동적 노이즈 K 자동 적용</span>
                </label>
              )}

              <label title="여러 종목 리스트를 직접 넣거나, 거래량 폭발·변동성 확대·시초가 갭·종가베팅·과매도 반등·외국인/기관 쌍끌이 등 자동 추출 로직을 선택합니다">
                <span>🔍 종목 추출 로직</span>
                <select
                  value={dtExtractor}
                  onChange={(e) => { setDtExtractor(e.target.value); setLockedSymbols([]); setExtPreview(null) }}
                >
                  {extractors.map((ext) => (
                    <option key={ext.id} value={ext.id} disabled={ext.kr_only && market !== 'KR'}>
                      {ext.badge} · {ext.name}
                    </option>
                  ))}
                  {extractors.length === 0 && <option value="volume_surge">🔥 거래량 폭발 · 대금 급증 주도주</option>}
                </select>
              </label>

              {dtExtractor !== 'custom_list' && (
                <label title="추출한 후보 종목을 매일 새로 바꿀지, 처음 추출한 종목을 고정해 계속 운용할지, 아니면 장중 실시간으로 갱신할지 고릅니다">
                  <span>후보 종목 갱신 방식</span>
                  <select
                    value={extractMode}
                    onChange={(e) => {
                      const next = e.target.value as ExtractMode
                      setExtractMode(next)
                      if (next === 'once' && lockedSymbols.length === 0) {
                        void runExtractorPreview(false, { lockResult: true })
                      }
                    }}
                  >
                    <option value="daily">📅 매일 새로 추출 (하루 1회 자동 갱신)</option>
                    <option value="once">📌 처음 추출한 종목으로 계속 유지 (고정)</option>
                    <option value="intraday">🔄 장중 실시간 재추출 (매 스캔마다 갱신)</option>
                  </select>
                </label>
              )}

              {activeExtMeta?.uses_universe && (
                <label title="추출 로직이 스캔할 대상 종목 묶음(코스피/코스닥 150, 미국 나스닥 50 등)을 선택합니다">
                  <span>추출 대상 시장 묶음</span>
                  <select
                    value={dtUniverse}
                    onChange={(e) => { setDtUniverse(e.target.value); setLockedSymbols([]); setExtPreview(null) }}
                  >
                    {(extUniverses[market] ?? rotUniverses[market] ?? []).map((u) => (
                      <option key={u.id} value={u.id}>{u.name}</option>
                    ))}
                  </select>
                </label>
              )}

              {(dtExtractor === 'custom_list' || (activeExtMeta?.uses_universe && dtUniverse === 'custom')) && (
                <CustomSymbolPicker
                  market={market}
                  value={dtCustom}
                  onChange={(next) => { setDtCustom(next); setLockedSymbols([]); setExtPreview(null) }}
                  watchlist={watch}
                  knownNames={pickedNames}
                  onResolveName={rememberPickedName}
                  minCount={2}
                  maxCount={20}
                  title={
                    dtExtractor === 'custom_list'
                      ? '📋 직접 지정 단타 종목 (2~20개)'
                      : '🎯 직접 고른 자동 추출 후보군 (2~20개)'
                  }
                  hint={
                    dtExtractor === 'custom_list'
                      ? '고른 종목 전체를 그대로 감시하며 단타 신호가 뜬 종목에 진입합니다.'
                      : `내가 고른 아래 종목들 안에서만 [${activeExtMeta?.name ?? '선택한 추출 로직'}]으로 상위 ${dtScanLimit}개 종목을 자동 선별합니다.`
                  }
                />
              )}

              {dtExtractor === 'kiwoom_condition' && (
                <label title="PC 영웅문4 HTS에 서버 저장해 둔 조건검색식을 선택합니다">
                  <span>
                    영웅문 조건검색식{' '}
                    <button
                      type="button"
                      className="link small"
                      disabled={kwCondLoading}
                      onClick={() => void loadKiwoomConditions()}
                    >
                      {kwCondLoading ? '불러오는 중…' : '새로고침'}
                    </button>
                  </span>
                  {kwConditions.length > 0 ? (
                    <select
                      value={scalpCondSeq}
                      onChange={(e) => {
                        const seq = e.target.value
                        setScalpCondSeq(seq)
                        const hit = kwConditions.find((c) => c.seq === seq)
                        setScalpCondName(hit?.name ?? '')
                      }}
                    >
                      {kwConditions.map((c) => (
                        <option key={c.seq} value={c.seq}>#{c.seq} {c.name}</option>
                      ))}
                    </select>
                  ) : (
                    <input
                      value={scalpCondSeq}
                      placeholder="조건식 번호(예: 0) 또는 위 새로고침"
                      onChange={(e) => setScalpCondSeq(e.target.value)}
                    />
                  )}
                  {kwCondErr && <span className="error small">{kwCondErr}</span>}
                </label>
              )}

              <label title="추출 로직이 뽑은 상위 몇 개 종목의 차트를 장중에 실시간 감시할지 정합니다 (기본 6개, 2~15개)">
                <span>후보 감시 종목 수</span>
                <input
                  type="number"
                  min={2}
                  max={15}
                  step={1}
                  value={dtScanLimit}
                  onChange={(e) => setDtScanLimit(Math.max(2, Math.min(15, Math.floor(Number(e.target.value)))))}
                />
              </label>
              <label title="운용 자금을 이 개수만큼 균등 분할해 동시에 들고 있을 최대 종목 수입니다 (1~5종목)">
                <span>동시 최대 보유 종목 수</span>
                <input
                  type="number"
                  min={1}
                  max={5}
                  step={1}
                  value={dtMaxPos}
                  onChange={(e) => setDtMaxPos(Math.max(1, Math.min(5, Math.floor(Number(e.target.value)))))}
                />
              </label>
              <label title="과매매와 수수료 누적을 막기 위한 하루 최대 진입 횟수입니다 (1~30회)">
                <span>하루 최대 매매 횟수</span>
                <input
                  type="number"
                  min={1}
                  max={30}
                  step={1}
                  value={dtMaxTrades}
                  onChange={(e) => setDtMaxTrades(Math.max(1, Math.min(30, Math.floor(Number(e.target.value)))))}
                />
              </label>
            </>
          )}

          {isScalp && (
            <>
              <label title="실시간 스캘핑 후보 종목을 어디서 가져올지 고릅니다 (영웅문 조건검색식 · 자동 종목 추출기 · 직접 지정 목록)">
                <span>후보 종목 소스</span>
                <select
                  value={scalpSource}
                  disabled={holding}
                  onChange={(e) => { setScalpSource(e.target.value as ScalpSource); setExtPreview(null) }}
                >
                  <option value="kiwoom_condition" disabled={market !== 'KR'}>
                    🟣 영웅문 HTS 조건검색식 (키움 국내 전용)
                  </option>
                  <option value="extractor">🔥 자동 종목 추출 로직 (거래량폭발·변동성·갭·쌍끌이)</option>
                  <option value="watchlist">📋 직접 지정 주도주 목록 (토스·키움 공용)</option>
                </select>
              </label>

              {scalpSource === 'kiwoom_condition' ? (
                <label title="PC 영웅문4 HTS에 서버 저장해 둔 조건검색식을 선택합니다">
                  <span>
                    영웅문 조건검색식{' '}
                    <button
                      type="button"
                      className="link small"
                      disabled={kwCondLoading}
                      onClick={() => void loadKiwoomConditions()}
                    >
                      {kwCondLoading ? '불러오는 중…' : '새로고침'}
                    </button>
                  </span>
                  {kwConditions.length > 0 ? (
                    <select
                      value={scalpCondSeq}
                      disabled={holding}
                      onChange={(e) => {
                        const seq = e.target.value
                        setScalpCondSeq(seq)
                        const hit = kwConditions.find((c) => c.seq === seq)
                        setScalpCondName(hit?.name ?? '')
                      }}
                    >
                      {kwConditions.map((c) => (
                        <option key={c.seq} value={c.seq}>#{c.seq} {c.name}</option>
                      ))}
                    </select>
                  ) : (
                    <input
                      value={scalpCondSeq}
                      disabled={holding}
                      placeholder="조건식 번호(예: 0) 또는 위 새로고침"
                      onChange={(e) => setScalpCondSeq(e.target.value)}
                    />
                  )}
                  {kwCondErr && <span className="error small">{kwCondErr}</span>}
                </label>
              ) : scalpSource === 'extractor' ? (
                <>
                  <label title="스캘핑 후보 종목을 자동으로 뽑아줄 추출 로직을 선택합니다">
                    <span>🔍 종목 추출 로직</span>
                    <select
                      value={dtExtractor}
                      onChange={(e) => { setDtExtractor(e.target.value); setExtPreview(null) }}
                    >
                      {scalpAlgoExtractors.map((ext) => (
                        <option key={ext.id} value={ext.id} disabled={ext.kr_only && market !== 'KR'}>
                          {ext.badge} · {ext.name}
                        </option>
                      ))}
                    </select>
                  </label>
                  {activeScalpExtMeta?.uses_universe && (
                    <label title="추출 로직이 스캔할 대상 종목 묶음을 선택합니다">
                      <span>추출 대상 시장 묶음</span>
                      <select
                        value={dtUniverse}
                        onChange={(e) => { setDtUniverse(e.target.value); setExtPreview(null) }}
                      >
                        {(extUniverses[market] ?? rotUniverses[market] ?? []).map((u) => (
                          <option key={u.id} value={u.id}>{u.name}</option>
                        ))}
                      </select>
                    </label>
                  )}
                  {activeScalpExtMeta?.uses_universe && dtUniverse === 'custom' && (
                    <CustomSymbolPicker
                      market={market}
                      value={scalpCustom}
                      onChange={(next) => { setScalpCustom(next); setExtPreview(null) }}
                      watchlist={watch}
                      knownNames={pickedNames}
                      onResolveName={rememberPickedName}
                      minCount={2}
                      maxCount={15}
                      title="🎯 스캘핑 자동 추출 후보군 (2~15개)"
                      hint="직접 고른 종목들 안에서만 추출 로직으로 상위 스캘핑 대장주를 선별합니다."
                    />
                  )}
                </>
              ) : (
                <CustomSymbolPicker
                  market={market}
                  value={scalpCustom}
                  onChange={setScalpCustom}
                  watchlist={watch}
                  knownNames={pickedNames}
                  onResolveName={rememberPickedName}
                  minCount={1}
                  maxCount={15}
                  title="📋 감시 주도주 선택 (1~15개)"
                  hint="장중 체결강도와 호가를 감시할 주도주를 검색하거나 관심종목에서 클릭해 고릅니다."
                />
              )}

              <label title="매수 체결량이 매도 체결량보다 얼마나 압도적이어야 진입할지 정합니다 (한봉호·창원개미 기준 120~150% 이상)">
                <span>최소 체결강도 (%)</span>
                <input
                  type="number"
                  min={80}
                  max={500}
                  step={5}
                  value={scalpMinStrength}
                  onChange={(e) => setScalpMinStrength(Number(e.target.value))}
                />
              </label>
              <label title="당일 주도주 탄력을 확인하기 위한 최소 상승률(%)입니다 (예: +1% 이상 빨간불 종목만)">
                <span>당일 최소 등락률 (%)</span>
                <input
                  type="number"
                  min={-10}
                  max={25}
                  step={0.5}
                  value={scalpMinGain}
                  onChange={(e) => setScalpMinGain(Number(e.target.value))}
                />
              </label>
              <label title="상한가 직전 과열 추격 매수를 막기 위한 최대 상승률 상한(%)입니다 (기본 22%)">
                <span>당일 최대 등락률 (%)</span>
                <input
                  type="number"
                  min={1}
                  max={29.5}
                  step={0.5}
                  value={scalpMaxGain}
                  onChange={(e) => setScalpMaxGain(Number(e.target.value))}
                />
              </label>
              <label className="check" style={{ alignSelf: 'end' }} title="켜면 현재가가 당일 거래량 가중 평균가(VWAP) 위에 있는 강한 종목에만 진입합니다">
                <input
                  type="checkbox"
                  checked={scalpAboveVwap}
                  onChange={(e) => setScalpAboveVwap(e.target.checked)}
                />
                <span>당일 VWAP 위 종목만 진입</span>
              </label>
              <label title="매수가 대비 이 수익률(%)에 도달하면 지체 없이 익절합니다 (스캘핑 권장 1.5~3%)">
                <span>스캘핑 목표 익절 (%)</span>
                <input
                  type="number"
                  min={0.3}
                  max={20}
                  step={0.1}
                  value={scalpTp}
                  onChange={(e) => setScalpTp(Number(e.target.value))}
                />
              </label>
              <label title="진입 후 예상과 다르게 밀릴 때 즉시 끊어낼 칼손절 기준(%)입니다 (권장 0.8~1.5%)">
                <span>칼손절 기준 (%)</span>
                <input
                  type="number"
                  min={0.2}
                  max={10}
                  step={0.1}
                  value={scalpSl}
                  onChange={(e) => setScalpSl(Number(e.target.value))}
                />
              </label>
              <label title="수익 구간 진입 후 고점 대비 이 비율(%)만큼 밀리면 수익을 잠그며 익절합니다 (0=끔)">
                <span>고점 트레일링 익절 (%)</span>
                <input
                  type="number"
                  min={0}
                  max={10}
                  step={0.1}
                  value={scalpTrail}
                  onChange={(e) => setScalpTrail(Number(e.target.value))}
                />
              </label>
              <label title="동시에 들고 있을 최대 대장주 수입니다 (1~2개 집중 권장, 슬롯별로 자금을 균등 분할)">
                <span>동시 최대 종목 수</span>
                <input
                  type="number"
                  min={1}
                  max={5}
                  step={1}
                  value={scalpMaxPos}
                  onChange={(e) => setScalpMaxPos(Math.max(1, Math.min(5, Math.floor(Number(e.target.value)))))}
                />
              </label>
              <label title="뇌동매매와 수수료 누적을 막기 위한 하루 최대 스캘핑 진입 횟수입니다 (권장 3~5회)">
                <span>하루 최대 매매 횟수</span>
                <input
                  type="number"
                  min={1}
                  max={30}
                  step={1}
                  value={scalpMaxTrades}
                  onChange={(e) => setScalpMaxTrades(Math.max(1, Math.min(30, Math.floor(Number(e.target.value)))))}
                />
              </label>
              <label title="장 시작 후 몇 분 동안만 신규 진입을 허용할지 정합니다 (90분 = 오전 9:00~10:30 황금시간대, 0 = 장중 전체)">
                <span>개장 후 집중 매매 시간 (분, 0=전체)</span>
                <input
                  type="number"
                  min={0}
                  max={360}
                  step={15}
                  value={scalpWindowMins}
                  onChange={(e) => setScalpWindowMins(Math.max(0, Math.min(360, Math.floor(Number(e.target.value)))))}
                />
              </label>
            </>
          )}

          {isRot && (
            <>
              <label title="정기 순환매마다 어떤 퀀트 기준으로 상위 종목을 뽑을지 선택합니다">
                <span>종목 발굴 방식</span>
                <select value={rotPreset} disabled={holding} title="종목 발굴 공식을 선택합니다" onChange={(e) => setRotPreset(e.target.value)}>
                  {rotPresets.map((p) => (
                    <option key={p.id} value={p.id} disabled={p.kr_only && market !== 'KR'}>
                      {p.name}{p.kr_only && market !== 'KR' ? ' (국내 전용)' : ''}
                    </option>
                  ))}
                </select>
              </label>
              <label title="어느 대표 종목 묶음 안에서 상위 종목을 고를지 선택합니다">
                <span>후보 종목 묶음</span>
                <select value={rotUniverse} disabled={holding} title="스캔할 후보 종목 묶음을 선택합니다" onChange={(e) => setRotUniverse(e.target.value)}>
                  {(rotUniverses[market] ?? []).map((u) => (
                    <option key={u.id} value={u.id}>{u.name}</option>
                  ))}
                </select>
              </label>
              {rotUniverse === 'custom' && (
                <CustomSymbolPicker
                  market={market}
                  value={rotCustom}
                  onChange={setRotCustom}
                  watchlist={watch}
                  knownNames={pickedNames}
                  onResolveName={rememberPickedName}
                  minCount={2}
                  maxCount={20}
                  title="🎯 순환매 직접 후보군 (2~20개)"
                  hint="고른 종목들 사이에서만 순위를 매겨 상위 종목으로 자동 순환 교체합니다."
                />
              )}
              <label title="얼마나 자주 종목 순위를 다시 매겨 하위 탈락 종목을 교체할지 선택합니다">
                <span>순환 교체 주기</span>
                <select value={rotCadence} title="순환 교체 주기를 선택합니다" onChange={(e) => setRotCadence(e.target.value as RotationCadence)}>
                  <option value="weekly">매주 초</option>
                  <option value="biweekly">격주 (2주마다)</option>
                  <option value="monthly">매월 초</option>
                </select>
              </label>
              <label title="점수가 가장 높은 상위 몇 종목에 똑같이 나누어 투자할지 정합니다 (2~15종목)">
                <span>상위 편입 수 (개)</span>
                <input type="number" min={2} max={15} step={1} value={rotTopN} title="보유할 상위 종목 개수 (2~15)"
                       onChange={(e) => {
                         const v = Math.max(2, Math.min(15, Math.floor(Number(e.target.value))))
                         setRotTopN(v)
                         if (rotBuffer < v) setRotBuffer(v)
                       }} />
              </label>
              <label title="이미 보유 중인 종목은 이 순위 안에 남아 있으면 굳이 팔지 않고 유지해 수수료와 세금을 아낍니다 (예: 상위 5개 매수, 10위 안이면 유지)">
                <span>유지 버퍼 순위 (위)</span>
                <input type="number" min={rotTopN} max={40} step={1} value={rotBuffer} title="보유 종목을 팔지 않고 유지할 허용 순위"
                       onChange={(e) => setRotBuffer(Math.max(rotTopN, Math.min(40, Math.floor(Number(e.target.value)))))} />
              </label>
            </>
          )}

          {isRebal && pModel && (
            <>
              <label title="여러 자산의 목표 비중을 계산할 자산배분 모델을 선택합니다">
                <span>자산배분 이론</span>
                <select value={pModel.id} disabled={holding} title="여러 자산의 목표 비중을 계산할 자산배분 모델을 선택합니다" onChange={(e) => switchModel(e.target.value)}>
                  {portfolioModels.map((m) => <option key={m.id} value={m.id}>{m.name}</option>)}
                </select>
              </label>
              <label title="얼마나 자주 포트폴리오 비중을 점검하고 다시 맞출지 주기를 선택합니다">
                <span>리밸런싱 주기</span>
                <select value={rebalance} title="얼마나 자주 포트폴리오 비중을 점검하고 다시 맞출지 주기를 선택합니다" onChange={(e) => setRebalance(e.target.value as RebalanceMode)}>
                  {REBAL_OPTIONS.map((o) => <option key={o.id} value={o.id}>{o.label}</option>)}
                </select>
              </label>
              {rebalance === 'drift' && (
                <label title="목표 비중에서 몇 %p 이상 벗어났을 때만 사고팔아 비중을 다시 맞출지 정합니다">
                  <span>허용 비중 편차 (%)</span>
                  <input
                    type="number"
                    min={0.5}
                    max={50}
                    step={0.5}
                    value={driftPct}
                    title="목표 비중에서 몇 %p 이상 벗어났을 때만 사고팔아 비중을 다시 맞출지 정합니다"
                    onChange={(e) => setDriftPct(Number(e.target.value))}
                  />
                </label>
              )}
              <label className="check" style={{ alignSelf: 'end' }} title="켜면 기존 보유 주식을 절대 매도하지 않고(세금·수수료 절감), 계좌에 새로 들어온 예수금·배당금으로 비중이 부족한 종목만 채워 넣습니다">
                <input type="checkbox" checked={buyOnly} onChange={(e) => setBuyOnly(e.target.checked)} />
                <span>무매도 추가입금 리밸런싱 (Buy-Only)</span>
              </label>
            </>
          )}

          <label title={bot ? (bot.mode === 'paper' ? '모의투자에서 이 봇에 배정할 가상 원금입니다 (실제 계좌와 무관)' : '이 봇 하나에 맡길 실제 계좌 최대 운용 금액입니다 (이 한도 안에서만 주문 수량을 계산합니다)') : '이 봇 하나에 맡길 최대 운용 금액입니다. 새로 만든 봇은 안전한 가상 금액(모의 모드)으로 시작합니다.'}>
            <span>
              {bot
                ? bot.mode === 'paper'
                  ? `🧪 가상 운용 자금 (${market === 'KR' ? '원' : 'USD'})`
                  : `💰 실제 운용 자금 (${market === 'KR' ? '원' : 'USD'})`
                : `운용 자금 (${market === 'KR' ? '원' : 'USD'})`}{' '}
              <span className="muted small">
                {bot ? (bot.mode === 'paper' ? '· 모의 원금' : '· 실제 계좌 한도') : '· 처음엔 가상(모의)으로 시작'}
              </span>
            </span>
            <input
              type="number"
              min={1}
              value={capital}
              title="이 봇 하나에 맡길 최대 운용 금액입니다"
              onChange={(e) => setCapital(Number(e.target.value))}
            />
          </label>

          {!isRebal && !isRot && !isDca && !isWebhook && !isScalp && meta?.params.map((p) => {
            const tip = getParamHint(meta.id, p.key, p.label, p.min, p.max)
            const dynamicKActive = isMultiDt && meta.id === 'vol_breakout' && useNoiseK && p.key === 'k'
            return (
              <label key={p.key} title={dynamicKActive ? '종목별 동적 노이즈 K가 켜져 있어 각 종목의 20일 노이즈 비율이 우선 적용되며, 계산 불가 시 이 값을 기본값으로 씁니다' : tip}>
                <span>{p.label}{dynamicKActive && <span className="muted small"> (동적 K 우선)</span>}</span>
                <input type="number" step={p.step} min={p.min} max={p.max} value={value(p.key, p.default)} title={tip}
                       onChange={(e) => setParams({ ...params, [p.key]: Number(e.target.value) })} />
              </label>
            )
          })}

          {isRebal && pModel?.params.map((p) => {
            const tip = getParamHint(pModel.id, p.key, p.label, p.min, p.max)
            return (
              <label key={p.key} title={tip}>
                <span>{p.label}</span>
                <input type="number" step={p.step} min={p.min} max={p.max} value={value(p.key, p.default)} title={tip}
                       onChange={(e) => setParams({ ...params, [p.key]: Number(e.target.value) })} />
              </label>
            )
          })}

          <label title="봇 목록에서 구분하기 쉬운 별명을 입력합니다 (비워두면 전략과 종목 이름으로 자동 지정됩니다)">
            <span>이름 <span className="muted small">(선택)</span></span>
            <input value={name} title="봇 목록에서 구분하기 쉬운 별명을 입력합니다 (비워두면 자동 생성)" onChange={(e) => setName(e.target.value)}
                   placeholder={
                     isRebal
                       ? (pModel ? `${pModel.name} (${market})` : '')
                       : isMultiDt
                         ? (meta ? `멀티단타 · ${meta.name}` : '')
                         : isCustomStrat
                           ? `${customStratRec?.definition.name ?? bot?.custom_strategy_name ?? '커스텀 전략'} · ${symbol}`
                           : (meta ? `${meta.name} · ${symbol}` : '')
                   } />
          </label>
        </div>

        {(isMultiDt || (isScalp && scalpSource === 'extractor')) && (
          <div className="extractor-preview-box">
            <div className="extractor-preview-head">
              <div>
                <b>{activeExtMeta?.badge ?? '🔍'} {activeExtMeta?.name ?? '종목 추출 로직'}</b>
                {activeExtMeta?.summary && <p className="muted small" style={{ margin: '2px 0 0' }}>{activeExtMeta.summary}</p>}
              </div>
              <button
                type="button"
                className="small"
                disabled={extPreviewBusy}
                title={
                  isMultiDt && extractMode === 'once'
                    ? '지금 추출한 종목으로 고정 목록을 새로 채웁니다'
                    : '지금 설정한 추출 로직으로 어떤 종목들이 뽑히는지 실시간으로 미리 확인합니다'
                }
                onClick={() => void runExtractorPreview(isScalp, { lockResult: isMultiDt && extractMode === 'once' })}
              >
                {extPreviewBusy
                  ? '추출 중…'
                  : isMultiDt && extractMode === 'once'
                    ? '🔄 지금 추출해서 종목 고정'
                    : '🔍 추출 종목 미리보기'}
              </button>
            </div>
            {isMultiDt && (dtExtractor === 'custom_list' || (activeExtMeta?.uses_universe && dtUniverse === 'custom')) && (() => {
              const parsed = parseCustomSymbols(dtCustom, 20)
              if (!parsed.length) return null
              const isCustomPool = dtExtractor !== 'custom_list'
              return (
                <div className="locked-symbols-bar">
                  <div className="small">
                    <b>
                      {isCustomPool
                        ? `🎯 직접 고른 추출 후보군 (${parsed.length}개)`
                        : `📋 직접 픽한 감시 종목 (${parsed.length}개)`}
                    </b>{' '}
                    <span className="muted">
                      {isCustomPool
                        ? `— 이 종목들 안에서만 추출 로직으로 상위 ${Math.min(dtScanLimit, parsed.length)}개를 자동 선별합니다`
                        : '— 생성 즉시 이 종목들이 봇 카드와 상세 화면에 표시됩니다'}
                    </span>
                  </div>
                  <div className="locked-chips">
                    {parsed.map((sym) => {
                      const wHit = watch.find((w) => w.market === market && w.symbol.toUpperCase() === sym)
                      const pHit = extPreview?.items.find((it) => it.symbol.toUpperCase() === sym)
                      const kName = pickedNames[sym]
                      const nm =
                        (pHit?.name && pHit.name !== sym ? pHit.name : '') ||
                        (kName && kName !== sym ? kName : '') ||
                        (wHit?.name && wHit.name !== sym ? wHit.name : '')
                      return (
                        <span key={sym} className="locked-chip">
                          {nm ? `${nm} (${sym})` : sym}
                        </span>
                      )
                    })}
                  </div>
                </div>
              )
            })()}
            {isMultiDt && dtExtractor !== 'custom_list' && extractMode !== 'once' && extPreview && extPreview.items.length > 0 && (
              <div className="locked-symbols-bar">
                <div className="small">
                  <b>
                    {extractMode === 'daily'
                      ? `📅 오늘 자동 선택될 종목 (${extPreview.items.length}개)`
                      : `🔄 자동 선택 예정 종목 (${extPreview.items.length}개)`}
                  </b>{' '}
                  <span className="muted">
                    {extractMode === 'daily'
                      ? '— 생성 직후 이 종목들로 감시를 시작하며, 다음 거래일에 자동 갱신됩니다'
                      : '— 생성 직후 이 종목들이 표시되며, 장중 스캔마다 실시간 갱신됩니다'}
                  </span>
                </div>
                <div className="locked-chips">
                  {extPreview.items.map((it) => (
                    <span key={it.symbol} className="locked-chip">
                      {it.name !== it.symbol ? `${it.name} (${it.symbol})` : it.symbol}
                    </span>
                  ))}
                </div>
              </div>
            )}
            {isMultiDt && dtExtractor !== 'custom_list' && extractMode === 'once' && (() => {
              const mergedNames: Record<string, string> = { ...pickedNames }
              for (const it of extPreview?.items ?? []) {
                if (it.name && it.name !== it.symbol) mergedNames[it.symbol.toUpperCase()] = it.name
              }
              return (
                <div style={{ marginTop: 8 }}>
                  <CustomSymbolPicker
                    market={market}
                    value={lockedSymbols.join(', ')}
                    onChange={(next) => setLockedSymbols(parseCustomSymbols(next, 20))}
                    watchlist={watch}
                    knownNames={mergedNames}
                    onResolveName={rememberPickedName}
                    minCount={1}
                    maxCount={20}
                    title="📌 고정 운용 종목 (검색·클릭으로 추가 / × 삭제)"
                    hint={
                      lockedSymbols.length > 0
                        ? '이 종목들로 매일 계속 운용합니다. 원하는 종목을 검색하거나 관심종목에서 클릭해 바로 추가·삭제할 수 있습니다.'
                        : '위 [지금 추출해서 종목 고정]을 누르거나, 아래에서 직접 검색·클릭해 원하는 종목을 담아 고정하세요.'
                    }
                  />
                </div>
              )
            })()}
            {extPreviewErr && <p className="error small" style={{ margin: '4px 0 0' }}>{extPreviewErr}</p>}
            {extPreview && (
              <div className="trades-wrap" style={{ marginTop: 8, maxHeight: 200 }}>
                <table className="trades left-first">
                  <thead>
                    <tr>
                      <th>종목</th>
                      <th>현재가</th>
                      <th>등락</th>
                      <th>점수</th>
                      <th>추출 근거</th>
                      {isMultiDt && dtExtractor !== 'custom_list' && extractMode === 'once' && <th>고정</th>}
                    </tr>
                  </thead>
                  <tbody>
                    {extPreview.items.map((it) => {
                      const symUp = it.symbol.toUpperCase()
                      const isLocked = lockedSymbols.includes(symUp)
                      return (
                        <tr key={it.symbol}>
                          <td>
                            <b>{it.name !== it.symbol ? `${it.name} (${it.symbol})` : it.symbol}</b>
                            {it.qualified && <span className="match-badge">적합</span>}
                          </td>
                          <td>{it.price > 0 ? priceFormatter(market)(it.price) : '-'}</td>
                          <td className={it.change_pct > 0 ? 'up' : it.change_pct < 0 ? 'down' : 'muted'}>
                            {it.price > 0 ? `${it.change_pct > 0 ? '+' : ''}${it.change_pct.toFixed(2)}%` : '-'}
                          </td>
                          <td><b>{it.score.toFixed(0)}</b></td>
                          <td className="small">
                            <div className="reason-tags">
                              {it.tags.map((tg, idx) => (
                                <span key={idx} className="reason-tag">{tg}</span>
                              ))}
                            </div>
                          </td>
                          {isMultiDt && dtExtractor !== 'custom_list' && extractMode === 'once' && (
                            <td>
                              <button
                                type="button"
                                className={`picker-toggle-chip ${isLocked ? 'active' : ''}`}
                                onClick={() => {
                                  if (it.name && it.name !== it.symbol) rememberPickedName(symUp, it.name)
                                  setLockedSymbols((prev) =>
                                    prev.includes(symUp)
                                      ? prev.filter((x) => x !== symUp)
                                      : prev.length >= 20
                                        ? prev
                                        : [...prev, symUp],
                                  )
                                }}
                              >
                                {isLocked ? '✓ 담김' : '+ 담기'}
                              </button>
                            </td>
                          )}
                        </tr>
                      )
                    })}
                    {extPreview.items.length === 0 && (
                      <tr><td colSpan={isMultiDt && dtExtractor !== 'custom_list' && extractMode === 'once' ? 6 : 5} className="muted small">추출된 후보 종목이 없습니다.</td></tr>
                    )}
                  </tbody>
                </table>
              </div>
            )}
          </div>
        )}

        {!isRebal && !isRot && !isDca && !isScalp && (
          <fieldset className="costs" style={{ marginTop: 10 }}>
            <legend>🛡️ 공통 보호막 · 토스 OCO 자동 연동 (0이면 끔)</legend>
            <div className="modal-grid">
              <label title="매수가 대비 이 비율(%)만큼 떨어지면 즉시 손절합니다. 실거래 시 토스증권 조건주문으로 자동 등록됩니다">
                <span>공통 손절 (%)</span>
                <input type="number" min={0} max={80} step={0.5} value={stopLossPct}
                       title="매수가 대비 이 비율(%)만큼 하락하면 즉시 손절합니다 (0 = 끔)"
                       onChange={(e) => setStopLossPct(Math.max(0, Number(e.target.value)))} />
              </label>
              <label title="매수가 대비 이 비율(%)만큼 오르면 목표 수익을 확정합니다. 손절과 함께 켜면 토스 OCO 양방향 주문으로 등록됩니다">
                <span>공통 목표 익절 (%)</span>
                <input type="number" min={0} max={80} step={0.5} value={takeProfitPct}
                       title="매수가 대비 이 비율(%)만큼 상승하면 목표 익절합니다 (0 = 끔)"
                       onChange={(e) => setTakeProfitPct(Math.max(0, Number(e.target.value)))} />
              </label>
              <label title="주가가 오른 뒤 보유 중 최고가 대비 이 비율(%)만큼 밀리면 익절선을 따라 올리며 수익을 잠급니다">
                <span>트레일링 스톱 (%)</span>
                <input type="number" min={0} max={80} step={0.5} value={trailingStopPct}
                       title="보유 중 최고가 대비 이 비율(%)만큼 하락하면 수익 보존 매도합니다 (0 = 끔)"
                       onChange={(e) => setTrailingStopPct(Math.max(0, Number(e.target.value)))} />
              </label>
            </div>
            <div style={{ marginTop: 10 }}>
              <div className="account-head" style={{ gap: 6, flexWrap: 'wrap', marginBottom: 4 }}>
                <span className="small" title="진입 후 시간이 지날수록 목표 익절률을 단계적으로 낮춰 자금 회전율을 높이는 Freqtrade 방식 익절 곡선입니다">
                  <b>⏱️ 시간별 목표 익절 곡선 (Minimal ROI)</b>
                </span>
                <div className="tabs">
                  {ROI_PRESETS.map((pr) => (
                    <button
                      key={pr.id}
                      type="button"
                      className="small"
                      title={pr.description}
                      onClick={() => setRoiTable(pr.steps.map((s) => ({ ...s })))}
                    >
                      {pr.label}
                    </button>
                  ))}
                  <button
                    type="button"
                    className="small"
                    disabled={roiTable.length >= 10}
                    onClick={() => {
                      const nextMin = roiTable.length ? roiTable[roiTable.length - 1].minutes + 60 : 0
                      setRoiTable([...roiTable, { minutes: nextMin, target_pct: 1.0 }])
                    }}
                  >
                    + 단계 추가
                  </button>
                </div>
              </div>
              {roiTable.length > 0 && (
                <div className="asset-editor">
                  {roiTable.map((st, idx) => (
                    <div key={idx} className="asset-row">
                      <span className="muted small" style={{ minWidth: 72 }}>{formatMinutesKorean(st.minutes)}</span>
                      <input
                        type="number"
                        min={0}
                        max={432000}
                        step={30}
                        value={st.minutes}
                        title="매수 진입 후 경과 시간(분 단위, 예: 120 = 2시간, 1440 = 1일)"
                        onChange={(e) =>
                          setRoiTable(roiTable.map((x, i) => (i === idx ? { ...x, minutes: Math.max(0, Math.floor(Number(e.target.value))) } : x)))
                        }
                      />
                      <span className="small muted">분 →</span>
                      <input
                        type="number"
                        min={-50}
                        max={200}
                        step={0.1}
                        value={st.target_pct}
                        title="해당 경과 시간 이후 도달하면 즉시 익절할 목표 수익률(%)"
                        onChange={(e) =>
                          setRoiTable(roiTable.map((x, i) => (i === idx ? { ...x, target_pct: Number(e.target.value) } : x)))
                        }
                      />
                      <span className="small muted">%</span>
                      <button
                        type="button"
                        className="link danger-link"
                        onClick={() => setRoiTable(roiTable.filter((_, i) => i !== idx))}
                      >
                        ×
                      </button>
                    </div>
                  ))}
                </div>
              )}
            </div>
          </fieldset>
        )}

        {!isRebal && !isWebhook && (
          <fieldset className="costs" style={{ marginTop: 10 }}>
            <legend>🚦 마켓 타이밍 신호등 필터 (하락장 방어)</legend>
            <div className="modal-grid">
              <label title="시장 전체 지수가 20일·60일 평균선 아래로 떨어진 하락장일 때 매수를 쉬거나 줄일지 선택합니다">
                <span>하락장 대응</span>
                <select value={mtMode} title="시장 하락장 대응 방식을 선택합니다" onChange={(e) => setMtMode(e.target.value as MarketTimingMode)}>
                  <option value="off">꺼짐 (항상 전략대로 매매)</option>
                  <option value="block_buy">하락장(🔴)에 신규 매수 중단</option>
                  <option value="half_size">하락장(🔴)에 매수 자금 50% 축소</option>
                  <option value="exit_all">하락장(🔴) 진입 시 즉시 현금 대피</option>
                </select>
              </label>
              {mtMode !== 'off' && (
                <label title="시장 상승·하락 온도를 판단할 대표 지수 ETF를 고릅니다">
                  <span>기준 시장 지수</span>
                  <select value={mtBench || (market === 'KR' ? '069500' : 'SPY')} title="기준 시장 지수를 선택합니다" onChange={(e) => setMtBench(e.target.value)}>
                    {market === 'KR' ? (
                      <>
                        <option value="069500">KODEX 200 (코스피)</option>
                        <option value="229200">KODEX 코스닥150</option>
                      </>
                    ) : (
                      <>
                        <option value="SPY">SPY (미국 S&P500)</option>
                        <option value="QQQ">QQQ (미국 나스닥100)</option>
                      </>
                    )}
                  </select>
                </label>
              )}
            </div>
          </fieldset>
        )}

        <fieldset className="costs" style={{ marginTop: 10 }}>
          <legend>🛑 서킷브레이커 · 연패 자동 휴식 (0이면 끔)</legend>
          <div className="account-head" style={{ flexWrap: 'wrap', gap: 6, marginBottom: 8 }}>
            <span className="muted small">다층 보호막 빠른 적용:</span>
            <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap' }}>
              {GUARD_PRESETS.map((pr) => (
                <button
                  key={pr.id}
                  type="button"
                  className="small"
                  title={pr.description}
                  onClick={() => {
                    setAvoidEarningsDays(pr.values.avoid_earnings_days ?? 0)
                    setSlWindowHours(pr.values.stoploss_window_hours ?? 0)
                    setSlLimitCount(pr.values.stoploss_limit_count ?? 0)
                    setSlLockHours(pr.values.stoploss_lock_hours ?? 0)
                    setSymCooldownHours(pr.values.symbol_cooldown_hours ?? 0)
                    setLpMinTrades(pr.values.low_profit_min_trades ?? 0)
                    setLpMinPct(pr.values.low_profit_min_pct ?? 0)
                    setLpLockHours(pr.values.low_profit_lock_hours ?? 0)
                  }}
                >
                  {pr.label}
                </button>
              ))}
            </div>
          </div>
          {(() => {
            const diag = diagnoseGuardConfig({
              max_drawdown_pct: maxDdPct,
              max_consecutive_losses: maxLossStreak,
              cooldown_days: cooldownDays,
              daily_loss_limit_pct: dailyLossPct,
              avoid_earnings_days: avoidEarningsDays,
              stoploss_window_hours: slWindowHours,
              stoploss_limit_count: slLimitCount,
              stoploss_lock_hours: slLockHours,
              symbol_cooldown_hours: symCooldownHours,
              low_profit_min_trades: lpMinTrades,
              low_profit_min_pct: lpMinPct,
              low_profit_lock_hours: lpLockHours,
            })
            return (
              <>
                {diag.warnings.map((w, idx) => (
                  <p key={idx} className="warn-text small" style={{ margin: '0 0 6px' }}>
                    ⚠️ {w}
                  </p>
                ))}
                <p className="muted small" style={{ margin: '0 0 8px' }}>
                  {diag.active.length > 0
                    ? `✓ 작동 중인 보호막: ${diag.active.join(' · ')}`
                    : '현재 켜진 보호막이 없습니다. 위 프리셋을 누르거나 원하는 항목을 1 이상 입력하세요.'}
                </p>
              </>
            )
          })()}
          <div className="modal-grid">
            <label title="봇 평가자산이 원금(또는 최고점) 대비 이 비율(%) 이상 줄어들면 즉시 봇을 끄고 보호 잠금합니다">
              <span>최대 허용 낙폭 (%)</span>
              <input type="number" min={0} max={80} step={1} value={maxDdPct}
                     title="봇 자산이 최고점 대비 이 비율(%) 이상 줄면 자동으로 봇을 일시정지합니다 (예: 10)"
                     onChange={(e) => setMaxDdPct(Math.max(0, Number(e.target.value)))} />
            </label>
            <label title="연속으로 손절이 이 횟수만큼 이어지면 시장과 전략이 안 맞는 시기로 보고 자동으로 봇을 멈춥니다">
              <span>연속 손절 한도 (회)</span>
              <input type="number" min={0} max={20} step={1} value={maxLossStreak}
                     title="연속 손절이 이 횟수에 도달하면 봇을 자동 중지합니다 (예: 3)"
                     onChange={(e) => setMaxLossStreak(Math.max(0, Math.floor(Number(e.target.value))))} />
            </label>
            <label title="손실로 청산한 직후 같은 종목에 곧바로 재진입해 연타를 맞지 않도록 며칠 동안 쉴지 정합니다">
              <span>손절 후 쿨다운 (일)</span>
              <input type="number" min={0} max={60} step={1} value={cooldownDays}
                     title="손절 직후 며칠 동안 신규 매수를 쉬어갈지 정합니다 (예: 3)"
                     onChange={(e) => setCooldownDays(Math.max(0, Math.floor(Number(e.target.value))))} />
            </label>
            <label title="하루 동안 전날 자산 대비 이 비율(%) 이상 손실이 나면 그날 남은 시간에는 신규 매수를 보류합니다">
              <span>일일 손실 한도 (%)</span>
              <input type="number" min={0} max={50} step={0.5} value={dailyLossPct}
                     title="전날 대비 당일 손실이 이 비율(%)을 넘으면 오늘 신규 매수를 중단합니다 (예: 5)"
                     onChange={(e) => setDailyLossPct(Math.max(0, Number(e.target.value)))} />
            </label>
            <label title="종목의 분기 실적발표일 전후 N일 동안은 급등락(어닝 쇼크) 위험을 피하기 위해 신규 진입을 자동으로 건너뜁니다 (0이면 끔)">
              <span>실적발표 전후 회피 (일)</span>
              <input type="number" min={0} max={14} step={1} value={avoidEarningsDays}
                     title="실적발표일 전후 이 일수(예: 2~3일) 동안은 신규 매수를 자동으로 피합니다 (0이면 사용 안 함)"
                     onChange={(e) => setAvoidEarningsDays(Math.max(0, Math.min(14, Math.floor(Number(e.target.value)))))} />
            </label>
            <label title="단기 시간창(예: 24시간) 내 일정 횟수 이상 손실이 몰리면 봇 전체를 임시 휴식시킵니다 (0이면 끔)">
              <span>단기 손절 감시창 (시간)</span>
              <input type="number" min={0} max={168} step={1} value={slWindowHours}
                     title="최근 몇 시간 동안의 손실 횟수를 감시할지 정합니다 (예: 24)"
                     onChange={(e) => setSlWindowHours(Math.max(0, Math.min(168, Math.floor(Number(e.target.value)))))} />
            </label>
            <label title="위 단기 감시창 안에 이 횟수 이상 손실이 나면 봇을 잠시 쉬게 합니다">
              <span>단기 손절 한도 (회)</span>
              <input type="number" min={0} max={20} step={1} value={slLimitCount}
                     title="감시창 내 허용 손실 횟수 (예: 3)"
                     onChange={(e) => setSlLimitCount(Math.max(0, Math.min(20, Math.floor(Number(e.target.value)))))} />
            </label>
            <label title="단기 손절 한도에 걸렸을 때 몇 시간 동안 신규 매수를 쉴지 정합니다">
              <span>단기 휴식 시간 (시간)</span>
              <input type="number" min={0} max={168} step={1} value={slLockHours}
                     title="단기 손절 보호 발동 시 휴식 시간 (예: 12)"
                     onChange={(e) => setSlLockHours(Math.max(0, Math.min(168, Math.floor(Number(e.target.value)))))} />
            </label>
            <label title="특정 종목에서 손절이 나면 그 종목만 일정 시간 동안 재매수하지 않습니다 (멀티봇의 다른 종목은 계속 매매)">
              <span>종목별 손절 쿨다운 (시간)</span>
              <input type="number" min={0} max={168} step={1} value={symCooldownHours}
                     title="손절한 바로 그 종목에 몇 시간 동안 재진입을 막을지 정합니다 (예: 6)"
                     onChange={(e) => setSymCooldownHours(Math.max(0, Math.min(168, Math.floor(Number(e.target.value)))))} />
            </label>
            <label title="최근 N회 청산 매매의 평균 수익률이 기준(%) 미만이면 장세가 맞지 않는다고 판단해 자동 휴식합니다 (0이면 끔)">
              <span>저수익 감시 매매수 (회)</span>
              <input type="number" min={0} max={50} step={1} value={lpMinTrades}
                     title="저수익 여부를 판단할 최소 최근 매매 횟수 (예: 4)"
                     onChange={(e) => setLpMinTrades(Math.max(0, Math.min(50, Math.floor(Number(e.target.value)))))} />
            </label>
            <label title="최근 매매 평균 수익률이 이 값(%)보다 낮으면 저수익 휴식 보호막이 발동합니다">
              <span>저수익 기준 수익률 (%)</span>
              <input type="number" min={-50} max={50} step={0.5} value={lpMinPct}
                     title="예: -1.5 입력 시 최근 평균 수익률이 -1.5% 미만이면 휴식"
                     onChange={(e) => setLpMinPct(Number(e.target.value))} />
            </label>
            <label title="저수익 보호막이 발동했을 때 몇 시간 동안 신규 진입을 쉴지 정합니다">
              <span>저수익 휴식 시간 (시간)</span>
              <input type="number" min={0} max={168} step={1} value={lpLockHours}
                     title="저수익 보호 발동 시 휴식 시간 (예: 24)"
                     onChange={(e) => setLpLockHours(Math.max(0, Math.min(168, Math.floor(Number(e.target.value)))))} />
            </label>
          </div>
        </fieldset>

        {isRebal && pModel && (
          <div style={{ marginTop: 10 }}>
            <div className="small muted" style={{ marginBottom: 6 }}>
              <b>편입 자산 ({assets.length}종목)</b> {holding && '· 보유 중에는 종목 변경 불가'}
            </div>
            <div className="asset-editor">
              {assets.map((a, idx) => (
                <div key={idx} className="asset-row">
                  <input value={a.symbol} disabled={holding} placeholder={market === 'KR' ? '069500' : 'SPY'}
                         title="포트폴리오에 담을 주식·ETF 종목 코드를 입력합니다 (예: 069500, SPY)"
                         onChange={(e) => setAssets(assets.map((x, i) => (i === idx ? { ...x, symbol: e.target.value.toUpperCase() } : x)))} />
                  {pModel.uses_roles && (
                    <select value={a.role} disabled={holding}
                            title="이 종목의 역할을 지정합니다 (공격: 수익 추구 / 방어: 하락장 대피처 / 감시병: 시장 위험 감지기 / 고정: 상시 보유)"
                            onChange={(e) => setAssets(assets.map((x, i) => (i === idx ? { ...x, role: e.target.value as PortfolioRole } : x)))}>
                      {(pModel.allowed_roles ?? ['offensive', 'defensive']).map((role) => (
                        <option key={role} value={role}>{ROLE_LABELS[role]}</option>
                      ))}
                    </select>
                  )}
                  {pModel.uses_weights && (
                    <input type="number" min={0} max={100} step={0.5} value={a.weight} title="전체 운용 자금 중 이 종목을 몇 % 담을지 목표 비중을 입력합니다"
                           onChange={(e) => setAssets(assets.map((x, i) => (i === idx ? { ...x, weight: Number(e.target.value) } : x)))} />
                  )}
                  {!holding && (
                    <button type="button" className="link danger-link" disabled={assets.length <= 2}
                            title="이 종목을 포트폴리오에서 뺍니다 (최소 2종목 필요)"
                            onClick={() => setAssets(assets.filter((_, i) => i !== idx))}>×</button>
                  )}
                </div>
              ))}
              {!holding && (
                <div className="tabs">
                  <button type="button" disabled={assets.length >= 16}
                          title="포트폴리오에 새 종목 입력 칸을 추가합니다 (최대 16종목)"
                          onClick={() => setAssets([...assets, { symbol: '', role: (pModel.allowed_roles ?? ['offensive'])[0], weight: 10 }])}>+ 종목 추가</button>
                  <button type="button" title="선택한 자산배분 이론의 표준 추천 ETF 구성으로 채웁니다" onClick={() => setAssets(pModel.presets[market] ?? [])}>기본 프리셋</button>
                </div>
              )}
            </div>
          </div>
        )}

        {isScalp && (
          <p className="muted small" style={{ marginTop: 10 }}>
            <b>⚡ 실전 고수형 조건검색 · 체결강도 스캘핑 봇 (한봉호·창원개미·홍인기 스타일)</b><br />
            장중 30초마다 영웅문 조건검색식(또는 직접 지정 주도주)에서 <b>실시간 체결강도·호가 스프레드·VWAP 위</b> 조건을 모두 통과한 최강 대장주에만 진입합니다.
            손절한 종목은 당일 재진입을 자동 차단하며, 장 마감 10분 전에는 모든 보유 물량을 강제 청산해 밤사이 갭 위험을 없앱니다.
          </p>
        )}
        {isWebhook && (
          <p className="muted small" style={{ marginTop: 10 }}>
            <b>🔗 외부 신호 웹훅(Webhook) 연동 안내</b><br />
            봇을 만든 뒤 상세 화면에서 전용 웹훅 주소(URL)와 <b>암호화 비밀 토큰</b>, 그리고 트레이딩뷰(TradingView) 알림창에 그대로 복사해 붙여넣을 수 있는 JSON 템플릿이 제공됩니다.
          </p>
        )}
        {!isRebal && !isRot && !isDca && !isWebhook && !isScalp && isCustomStrat && (
          <p className="muted small" style={{ marginTop: 10 }}>
            <b>🧩 노코드 커스텀 전략 · {customStratRec?.definition.name ?? bot?.custom_strategy_name ?? strategy}</b><br />
            {customStratRec?.summary_ko ?? '퀀트 랩 → 나만의 전략에서 만든 JSON 규칙을 매일 일봉 종가 기준으로 실행합니다.'}
          </p>
        )}
        {!isRebal && !isRot && !isDca && !isWebhook && !isScalp && meta && (
          <>
            <p className="muted small" style={{ marginTop: 10 }}>
              <b>{meta.theory}</b><br />{meta.summary}
            </p>
            <StrategyGuideBox theory={meta.theory} guide={meta.guide} />
          </>
        )}
        {isRebal && pModel && (
          <>
            <p className="muted small" style={{ marginTop: 10 }}>
              <b>{pModel.theory}</b><br />{pModel.summary}
            </p>
            <StrategyGuideBox theory={pModel.theory} guide={pModel.guide} />
          </>
        )}
        {error && <p className="error">{error}</p>}
        <div className="modal-actions">
          <button type="button" title="변경한 내용을 저장하지 않고 창을 닫습니다" onClick={onClose}>취소</button>
          <button
            type="submit"
            disabled={busy || !canSubmit}
            title={bot ? '수정한 봇 설정을 저장합니다' : '모의 모드·꺼진 상태로 안전하게 새 자동매매 봇을 만듭니다'}
          >
            {busy ? '저장 중…' : bot ? '저장' : '만들기'}
          </button>
        </div>
      </form>
    </div>
  )
}
