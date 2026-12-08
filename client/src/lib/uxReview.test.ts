import { afterEach, describe, expect, it, vi } from 'vitest'
import { diagnoseGuardConfig, GUARD_PRESETS } from './botProtections'
import { copyTextSafely } from './clipboard'
import { printTearsheetHtml } from './tearsheet'

describe('UX review improvements', () => {
  afterEach(() => {
    vi.restoreAllMocks()
    vi.unstubAllGlobals()
  })

  it('prints tearsheet via hidden iframe even when window.open returns null (noopener / popup blocker)', () => {
    const focusSpy = vi.fn()
    const printSpy = vi.fn()
    type MockIframe = {
      srcdoc: string
      style: Record<string, string>
      parentNode: { removeChild: ReturnType<typeof vi.fn> } | null
      onload: (() => void) | null
      setAttribute: ReturnType<typeof vi.fn>
      contentWindow: {
        focus: typeof focusSpy
        print: typeof printSpy
        addEventListener: (evt: string, fn: () => void) => void
      }
    }
    const captured: { iframe: MockIframe | null; afterPrint: (() => void) | null } = {
      iframe: null,
      afterPrint: null,
    }

    const removeChild = vi.fn(() => {
      if (captured.iframe) captured.iframe.parentNode = null
    })
    const appendChild = vi.fn((el: MockIframe) => {
      captured.iframe = el
      el.parentNode = { removeChild }
    })

    vi.stubGlobal('window', {
      open: vi.fn(() => null), // simulates blocked popup / spec noopener return null
    })
    vi.stubGlobal('document', {
      body: { appendChild },
      createElement: vi.fn(
        (): MockIframe => ({
          srcdoc: '',
          style: {},
          parentNode: null,
          onload: null,
          setAttribute: vi.fn(),
          contentWindow: {
            focus: focusSpy,
            print: printSpy,
            addEventListener: (evt: string, fn: () => void) => {
              if (evt === 'afterprint') captured.afterPrint = fn
            },
          },
        }),
      ),
    })

    printTearsheetHtml('<html><body>Report</body></html>')
    expect(appendChild).toHaveBeenCalledTimes(1)
    expect(captured.iframe?.srcdoc).toContain('Report')

    // Simulate iframe load -> triggers focus + print
    captured.iframe?.onload?.()
    expect(focusSpy).toHaveBeenCalledTimes(1)
    expect(printSpy).toHaveBeenCalledTimes(1)

    // Simulate browser firing afterprint -> cleans up hidden iframe
    expect(captured.afterPrint).not.toBeNull()
    captured.afterPrint?.()
    expect(removeChild).toHaveBeenCalledTimes(1)
  })

  it('diagnoses incomplete linked multi-layer guard fields and validates all protection presets', () => {
    // Missing stoploss_lock_hours -> must warn explicitly instead of silently appearing active
    const partialSl = diagnoseGuardConfig({
      stoploss_window_hours: 24,
      stoploss_limit_count: 3,
      stoploss_lock_hours: 0,
    })
    expect(partialSl.active).toHaveLength(0)
    expect(partialSl.warnings).toHaveLength(1)
    expect(partialSl.warnings[0]).toContain('단기 휴식 시간(시간)')

    // Missing low_profit_lock_hours -> must warn explicitly
    const partialLp = diagnoseGuardConfig({
      low_profit_min_trades: 4,
      low_profit_min_pct: -1.5,
      low_profit_lock_hours: 0,
    })
    expect(partialLp.active).toHaveLength(0)
    expect(partialLp.warnings).toHaveLength(1)
    expect(partialLp.warnings[0]).toContain('저수익 휴식 시간(시간)')

    // Every built-in one-click preset must be 100% consistent with zero warnings
    for (const preset of GUARD_PRESETS) {
      const diag = diagnoseGuardConfig(preset.values)
      expect(diag.warnings).toEqual([])
      if (preset.id === 'multilayer_off') {
        expect(diag.active).toEqual([])
      } else {
        expect(diag.active.length).toBeGreaterThanOrEqual(4)
      }
    }
  })

  it('copies text via Clipboard API, falls back to execCommand on rejection, and returns false on failure', async () => {
    // 1. Primary path: navigator.clipboard.writeText succeeds
    const writeText = vi.fn(async () => undefined)
    vi.stubGlobal('navigator', { clipboard: { writeText } })
    expect(await copyTextSafely('mt_mcp_sample_token')).toBe(true)
    expect(writeText).toHaveBeenCalledWith('mt_mcp_sample_token')

    // 2. Fallback path: clipboard API rejects (e.g. HTTP LAN), execCommand('copy') succeeds & cleans up textarea
    vi.stubGlobal('navigator', {
      clipboard: { writeText: vi.fn(async () => { throw new Error('NotAllowedError') }) },
    })
    const removeChild = vi.fn()
    const appendChild = vi.fn()
    const select = vi.fn()
    const execCommand = vi.fn(() => true)
    vi.stubGlobal('document', {
      body: { appendChild, removeChild },
      execCommand,
      createElement: vi.fn(() => ({
        value: '',
        style: {},
        setAttribute: vi.fn(),
        select,
      })),
    })
    expect(await copyTextSafely('https://example.com/api/mcp')).toBe(true)
    expect(select).toHaveBeenCalledTimes(1)
    expect(execCommand).toHaveBeenCalledWith('copy')
    expect(removeChild).toHaveBeenCalledTimes(1)

    // 3. Failure path: both clipboard API and execCommand fail -> returns false (no false "Copied" feedback)
    execCommand.mockReturnValueOnce(false)
    expect(await copyTextSafely('secret-token')).toBe(false)
    expect(await copyTextSafely('')).toBe(false)
  })
})
