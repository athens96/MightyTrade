import { useEffect, useId, useLayoutEffect, useRef, useState, type KeyboardEvent } from 'react'
import { useNavigate } from 'react-router-dom'
import type { Market, WatchItem } from '../../api/types'
import { useMarketData } from '../../context/MarketDataContext'
import { useSymbolSearch } from '../../hooks/useSymbolSearch'
import { deskPath, deskSections, stockKey } from '../../lib/marketDesk'
import './commands.css'

const shortcuts = [
  ...deskSections.map(section => ({ name: section.name, to: deskPath(section.id), keywords: section.keywords })),
  { name: '시세와 차트', to: '/', keywords: '호가 주가 차트' },
  { name: '퀀트 랩', to: '/quant', keywords: '종목 발굴 스크리너 백테스트 전략' },
  { name: '계좌', to: '/account', keywords: '보유 잔고 미체결' },
  { name: '자동매매', to: '/auto', keywords: '봇 모의' },
  { name: '설정', to: '/settings', keywords: '연결 증권사' },
]

type Entry = { type: 'stock'; stock: WatchItem } | { type: 'page'; page: typeof shortcuts[number] }

export default function CommandMenu({ onClose }: { onClose: () => void }) {
  const { activeMarket, setActiveMarket, setSelectedForMarket, watchlist } = useMarketData()
  const [market, setMarket] = useState<Market>(activeMarket)
  const [query, setQuery] = useState('')
  const [active, setActive] = useState(0)
  const dialog = useRef<HTMLDialogElement | null>(null)
  const input = useRef<HTMLInputElement | null>(null)
  const navigate = useNavigate()
  const id = useId()
  const term = query.trim().toLowerCase()
  const pages = shortcuts.filter(s => !term || `${s.name} ${s.keywords}`.toLowerCase().includes(term))
  const { stocks, searching, error } = useSymbolSearch(market, query, watchlist)
  const entries: Entry[] = [
    ...stocks.slice(0, term ? 10 : 4).map((stock): Entry => ({ type: 'stock', stock })),
    ...pages.map((page): Entry => ({ type: 'page', page })),
  ]
  const index = Math.min(active, entries.length - 1)

  useLayoutEffect(() => {
    const el = dialog.current
    el?.showModal()
    input.current?.focus()
    return () => el?.close()
  }, [])

  useEffect(() => {
    document.getElementById(`${id}-${index}`)?.scrollIntoView({ block: 'nearest' })
  }, [id, index])

  const select = (entry: Entry) => {
    if (entry.type === 'stock') {
      setActiveMarket(entry.stock.market)
      setSelectedForMarket(entry.stock.market, entry.stock)
    }
    onClose()
    navigate(entry.type === 'stock' ? '/desk' : entry.page.to)
  }

  const keyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.nativeEvent.isComposing || !entries.length) return
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault()
      setActive((index + (event.key === 'ArrowDown' ? 1 : -1) + entries.length) % entries.length)
    } else if (event.key === 'Enter' && entries[index]) {
      event.preventDefault()
      select(entries[index])
    }
  }

  return (
    <dialog className="market-commands" ref={dialog} aria-label="종목과 메뉴 검색" onCancel={onClose}
      onClick={e => { if (e.target === e.currentTarget) onClose() }}>
      <div>
        <div className="commands-head">
          <div role="group" aria-label="검색 시장">
            {(['KR', 'US'] as const).map(m => (
              <button type="button" key={m} aria-pressed={market === m}
                onClick={() => { setMarket(m); setActive(0); input.current?.focus() }}>{m === 'KR' ? '국내' : '미국'}</button>
            ))}
          </div>
          <input type="search" autoComplete="off" ref={input} maxLength={60}
            role="combobox" aria-label="종목명·코드 또는 메뉴 검색" aria-autocomplete="list"
            aria-expanded="true" aria-controls={id} aria-activedescendant={index >= 0 ? `${id}-${index}` : undefined}
            placeholder={market === 'KR' ? '종목·코드·메뉴 검색' : '미국 티커·메뉴 검색'}
            value={query} onChange={e => { setQuery(e.target.value); setActive(0) }} onKeyDown={keyDown} />
          <button type="button" aria-label="검색 닫기" onClick={onClose}>닫기</button>
        </div>
        <div id={id} className="commands-list" role="listbox" aria-label="검색 결과">
          {entries.map((entry, i) => (
            <button key={entry.type === 'stock' ? stockKey(entry.stock) : entry.page.to} type="button"
              role="option" aria-selected={index === i} id={`${id}-${i}`} tabIndex={-1}
              onMouseMove={() => setActive(i)} onClick={() => select(entry)}>
              {entry.type === 'stock' ? <>
                <span>{entry.stock.market}</span><b>{entry.stock.name}</b><small>{entry.stock.symbol}</small>
              </> : <>
                <span>이동</span><b>{entry.page.name}</b>
              </>}
              <i aria-hidden="true">↵</i>
            </button>
          ))}
        </div>
        <div className="commands-tip" role="status">
          {searching ? '종목을 검색하고 있습니다…' : error || (!entries.length ? '검색 결과가 없습니다. 시장을 확인하세요.' : '↑ ↓ 선택 · Enter 열기 · Esc 닫기')}
        </div>
      </div>
    </dialog>
  )
}
