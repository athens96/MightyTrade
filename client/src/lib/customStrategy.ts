import type {
  CustomCompareOp,
  CustomLogicOp,
  CustomOperand,
  CustomOperandKind,
  CustomOperandMeta,
  CustomStrategyDef,
} from '../api/quant'

export const CUSTOM_OP_SYMBOL: Record<CustomCompareOp, string> = {
  gt: '>',
  gte: '≥',
  lt: '<',
  lte: '≤',
  cross_above: '상향 돌파 ↗',
  cross_below: '하향 이탈 ↘',
}

export function describeOperandKo(op: CustomOperand): string {
  const p = op.period ?? 20
  let base = ''
  switch (op.kind) {
    case 'close': base = '종가'; break
    case 'open': base = '시가'; break
    case 'high': base = '고가'; break
    case 'low': base = '저가'; break
    case 'volume': base = '거래량'; break
    case 'sma': base = `${p}일 이평선`; break
    case 'ema': base = `${p}일 지수이평`; break
    case 'rsi': base = `RSI(${op.period ?? 14})`; break
    case 'bb_upper': base = `볼린저 상단(${p}, ${(op.mult ?? 2).toFixed(1)}σ)`; break
    case 'bb_lower': base = `볼린저 하단(${p}, ${(op.mult ?? 2).toFixed(1)}σ)`; break
    case 'highest': base = `직전 ${p}일 최고가`; break
    case 'lowest': base = `직전 ${op.period ?? 10}일 최저가`; break
    case 'vol_sma': base = `${p}일 평균거래량`; break
    case 'ibs': base = 'IBS(%)'; break
    case 'macd': base = 'MACD선'; break
    case 'macd_signal': base = 'MACD 시그널'; break
    case 'ret_pct': base = `${op.period ?? 5}일 수익률(%)`; break
    case 'const': base = `${op.value ?? 0}`; break
  }
  if (
    op.kind !== 'bb_upper' &&
    op.kind !== 'bb_lower' &&
    op.kind !== 'const' &&
    op.mult &&
    Math.abs(op.mult - 1) > 1e-6
  ) {
    return `${base}×${op.mult}`
  }
  return base
}

export function defaultOperandFor(kind: CustomOperandKind, catalog: CustomOperandMeta[]): CustomOperand {
  const m = catalog.find((x) => x.kind === kind)
  const out: CustomOperand = { kind }
  if (m?.uses_period) out.period = m.default_period ?? 20
  if (m?.uses_value) out.value = m.default_value ?? 30
  if (kind === 'bb_upper' || kind === 'bb_lower') out.mult = m?.default_mult ?? 2.0
  return out
}

export function summarizeCustomStrategyKo(def: CustomStrategyDef): { entry: string; exit: string } {
  const j = (op: CustomLogicOp) => (op === 'and' ? ' 그리고 ' : ' 또는 ')
  const entry = def.entry_rules
    .map((r) => `${describeOperandKo(r.left)} ${CUSTOM_OP_SYMBOL[r.op]} ${describeOperandKo(r.right)}`)
    .join(j(def.entry_logic))
  const exit =
    def.exit_rules.length === 0
      ? '공통 손절·익절 보호막으로만 청산'
      : def.exit_rules
          .map((r) => `${describeOperandKo(r.left)} ${CUSTOM_OP_SYMBOL[r.op]} ${describeOperandKo(r.right)}`)
          .join(j(def.exit_logic))
  return { entry, exit }
}
