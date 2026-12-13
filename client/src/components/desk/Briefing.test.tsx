import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import { NewsPanel } from '../research/ResearchPanels'
import Briefing from './Briefing'

describe('관심 뉴스 첫 화면', () => {
  it('첫 화면에 최대 여섯 종목의 조회 상태를 바로 표시한다', () => {
    const options = Array.from({ length: 7 }, (_, i) => ({ market: 'US' as const, symbol: 'A' + i, name: '종목 ' + i }))
    const html = renderToStaticMarkup(<Briefing market="US" options={options} onSelect={() => {}} />)
    expect(html).toContain('최근 기사를 불러오는 중')
    expect(html).toContain('0/6')
    expect(html).toContain('실적과 배당 일정을 확인하는 중')
    expect(html).not.toContain('검색 결과가 없습니다')
    expect(html).not.toContain('미국 시장 주요 뉴스')
  })

  it('관심종목이 없어도 선택한 시장의 뉴스를 불러온다', () => {
    for (const market of ['KR', 'US'] as const) {
      const html = renderToStaticMarkup(<Briefing market={market} options={[]} onSelect={() => {}} />)
      expect(html).toContain(market === 'KR' ? '국내 시장 주요 뉴스' : '미국 시장 주요 뉴스')
      expect(html).toContain('뉴스 조회 중')
      expect(html).not.toContain('다가오는 일정')
    }
  })

  it('공개 여부 미확인 제목은 원문 링크 없이 표시하고 이전 자료의 조회 시각을 알린다', () => {
    const feed = {
      market: 'US' as const, symbol: 'AAPL', source: 'google_news', stale: true, updated_at: '2026-12-11T20:00:00Z',
      news: [{ title: '공개 제목 <표>', link: '', publisher: '경제지', published_at: null }],
    }
    const html = renderToStaticMarkup(<NewsPanel data={feed} loading={false} error="" reload={() => {}} />)
    expect(html).toContain('공개 제목 &lt;표&gt;')
    expect(html).toContain('Google 뉴스')
    expect(html).toContain('2026.12.12 05:00')
    expect(html).not.toContain('href=')
  })
})
