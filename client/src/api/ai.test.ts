import { afterEach, describe, expect, it, vi } from 'vitest'
import { aiApi } from './ai'

afterEach(() => vi.unstubAllGlobals())

describe('무료 종목 진단', () => {
  it('이전 서버와 연결해도 외부 서비스를 선택하거나 키를 보내지 않는다', async () => {
    const request = vi.fn(async (_url: string, _init: RequestInit) => Response.json({ engine: 'quant_committee' }))
    vi.stubGlobal('fetch', request)
    const oldRequest = {
      market: 'US' as const, symbol: 'AAPL', mode: 'auto' as const, provider: 'openai' as const,
      api_key: 'inactive-test-value', force_refresh: true, order_context: { side: 'BUY', qty: 3 },
    }
    await aiApi.diagnose(oldRequest)
    expect(request).toHaveBeenCalledTimes(1)
    const [url, init] = request.mock.calls[0]
    expect(url).toBe('/api/ai/committee/diagnose')
    expect(JSON.parse(String(init.body))).toEqual({
      market: 'US', symbol: 'AAPL', mode: 'quant', force_refresh: true, order_context: { side: 'BUY', qty: 3 },
    })
  })
})
