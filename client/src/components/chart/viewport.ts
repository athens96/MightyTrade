export interface VisibleLogicalRange {
  from: number
  to: number
}

export interface InitialRangeOptions {
  containerWidth?: number
  visibleFrom?: number
}

const MIN_TARGET_BARS = 55
const MAX_TARGET_BARS = 150
const DEFAULT_TARGET_BARS = 120
const TARGET_BAR_PX = 7.5

/**
 * Compute an edge-to-edge visible logical range so switching timeframes/symbols
 * starts with candles filling the full chart width cleanly across desktop and mobile.
 */
export function computeInitialVisibleRange(
  candleCount: number,
  opts: InitialRangeOptions = {},
): VisibleLogicalRange | null {
  if (candleCount <= 0) return null

  const width = opts.containerWidth ?? 0
  const targetBars =
    width > 0
      ? Math.max(MIN_TARGET_BARS, Math.min(MAX_TARGET_BARS, Math.round(width / TARGET_BAR_PX)))
      : DEFAULT_TARGET_BARS

  const startIdx =
    opts.visibleFrom !== undefined && Number.isFinite(opts.visibleFrom)
      ? Math.max(0, Math.min(candleCount - 1, Math.floor(opts.visibleFrom)))
      : Math.max(0, candleCount - targetBars)

  const visibleBars = Math.max(1, candleCount - startIdx)
  // Small proportional breathing room on the right so the latest bar isn't clipped while filling ~98% width.
  const rightPad = Math.min(2.5, Math.max(0.5, visibleBars * 0.02))
  return {
    from: startIdx - 0.5,
    to: candleCount - 0.5 + rightPad,
  }
}
