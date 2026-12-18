import { describe, expect, it } from 'vitest'
import { commandPages, parseCommand } from './deskCommands'
import type { WatchItem } from '../api/types'

const watch: WatchItem[] = [
  { name: '삼성전자', symbol: '005930', market: 'KR' },
  { name: '애플', symbol: 'AAPL', market: 'US' },
  { name: 'KODEX 200', symbol: '069500', market: 'KR' },
]

describe('마켓 데스크 통합 검색', () => {
  it('공시·뉴스·차트는 키워드보다 메뉴 이름을 우선하고 띄어쓰기 차이를 허용한다', () => {
    for (const [q, name] of [['공시','공시·재무'],['뉴스','관심 뉴스'],['차트','시세와 차트'],
      ['종목비교','종목 비교'],['공시 재무','공시·재무'],['금리경제','금리·경제'],['호가','시세와 차트']]) {
      expect(commandPages(q)[0]?.name).toBe(name)
    }
    expect(commandPages('실거래 현황')[0]).toMatchObject({ to: '/positions' })
    expect(commandPages('수익률').some(p => p.to === '/positions')).toBe(true)
    expect(commandPages('')).toHaveLength(13)
  })
  it('확인된 종목명, 코드, 시장 접두어로 검색할 시장과 이동할 화면을 분리한다', () => {
    expect(parseCommand('  aapl   공시 ', 'KR', watch)).toEqual({ market:'US', term:'aapl', view:'disclosures' })
    expect(parseCommand('삼성전자 비교', 'US', watch)).toEqual({ market:'KR', term:'삼성전자', view:'compare' })
    expect(parseCommand('KODEX 200 차트', 'US', watch)).toEqual({ market:'KR', term:'KODEX 200', view:'chart' })
    expect(parseCommand('US BRK.B 재무', 'KR', [])).toEqual({ market:'US', term:'BRK.B', view:'disclosures' })
    expect(parseCommand('005930 계산', 'US', [])).toEqual({ market:'KR', term:'005930', view:'tools' })
    expect(parseCommand('AMZN 뉴스', 'KR', [])).toEqual({ market:'US', term:'AMZN', view:'summary' })
    expect(parseCommand('KR NAVER', 'US', watch)).toEqual({ market:'KR', term:'NAVER', view:null })
  })
  it('기존 메뉴와 여러 단어의 회사명, 지원하지 않는 동작은 임의로 해석하지 않는다', () => {
    for (const q of ['관심 뉴스','종목 비교','시장 공시 모아보기','종목 요약','한글 회사 이름','AAPL 매수','AAPL 주문','US']) {
      expect(parseCommand(q, 'KR', watch)).toEqual({market:'KR',term:q,view:null})
    }
    expect(parseCommand('AAPL 차트', 'KR', watch, 'KR').market).toBe('KR')
    expect(parseCommand('NAVER 비교', 'KR', [{ market:'KR',name:'NAVER',symbol:'035420' }]).market).toBe('KR')
  })
})
