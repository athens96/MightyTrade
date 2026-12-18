import { renderToStaticMarkup } from 'react-dom/server'
import { MemoryRouter } from 'react-router-dom'
import { describe, expect, it } from 'vitest'
import { positionsSnapshot } from '../../lib/accountSummary'
import { livePositions } from '../../lib/livePositions'
import PositionsView from './PositionsView'

const kr = { symbol: '005930', name: '삼성전자', currency: 'KRW', quantity: 3, averagePurchasePrice: 80000, lastPrice: 84000 }
const us = { symbol: 'AAPL', name: '애플', currency: 'USD', quantity: 0.5, averagePurchasePrice: 200, lastPrice: 192 }
const data = (items: unknown[], overrides = {}) => positionsSnapshot({
  broker: 'toss', as_of: '2026-12-18T01:02:03Z', holdings: { items }, ...overrides,
})
function view(snapshot: ReturnType<typeof positionsSnapshot> | null, error = '', loading = false) {
  const rows = livePositions(snapshot?.items ?? [], [])
  return renderToStaticMarkup(<MemoryRouter><PositionsView rows={rows} snapshot={snapshot}
    error={error} loading={loading} onReload={() => {}} onChart={() => {}} pollSeconds={20} /></MemoryRouter>)
}

describe('실거래 현황 화면', () => {
  it('가격과 수익률을 구분해 표시하고 한국시간과 종목별 차트 진입점을 제공한다', () => {
    const html = view(data([kr, us]))
    for (const text of ['10:02:03', '20초마다', '삼성전자', '84,000원', '+5.00%', '+12,000원', '252,000원',
      '애플 시세와 차트 열기', '$192.00', '−4.00%', '−$4.00', '0.5주', '평균단가', '매도 비용 차감 전']) {
      expect(html).toContain(text)
    }
    expect(html).not.toMatch(/매수 주문|매도 주문|주문하기|OTP/)
  })
  it('실제 미보유, 미연결, 조회 중, 모의투자, 일부 조회 실패를 구분한다', () => {
    expect(view(data([]))).toContain('보유한 종목이 없습니다')
    expect(view(null, '계좌 확인 필요')).toContain('증권사 연결 확인')
    expect(view(null, '', true)).toContain('실제 보유 종목을 조회하고 있습니다')
    const mock = view(data([kr], { broker: 'kiwoom', kiwoom_mock: true }))
    expect(mock).toContain('키움 모의 계좌')
    expect(mock).not.toContain('삼성전자')
    const partial = view(data([], { warnings: ['미국 보유 종목을 불러오지 못했습니다.'] }))
    expect(partial).not.toContain('보유한 종목이 없습니다')
    expect(partial).toContain('모두 확인하지 못했습니다')
  })
  it('이전 조회 결과 및 합계에 포함되지 않은 종목을 식별할 수 있다', () => {
    const stale = view(data([kr, { ...kr, symbol: '000660', lastPrice: null }]), '일시적인 오류입니다.')
    expect(stale).toContain('이전 조회 결과')
    expect(stale).toContain('평단을 확인한 1종목 기준')
    expect(stale).toContain('합계에서 뺐습니다')
    expect(stale).toContain('000660')
    expect(stale).not.toContain('0.00%')
  })
  it('소수점 아래 센트 단위의 시세 차이와 작은 손익을 0으로 반올림하지 않는다', () => {
    const html = view(data([{ ...us, averagePurchasePrice: 100.0025, lastPrice: 100.0015 }]))
    for (const text of ['$100.0025', '$100.0015', '−$0.0005', '−0.001%']) expect(html).toContain(text)
  })
})
