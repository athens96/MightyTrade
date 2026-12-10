import { useEffect, useMemo, useState } from 'react'
import { marketApi } from '../../api/market'
import type { Instrument, Market, WatchItem } from '../../api/types'
import {
  addCustomSymbols,
  formatCustomSymbols,
  parseCustomSymbols,
  toggleCustomSymbol,
} from '../../lib/customSymbols'

interface Props {
  market: Market
  value: string
  onChange: (nextCsv: string) => void
  watchlist: WatchItem[]
  knownNames?: Record<string, string>
  onResolveName?: (symbol: string, name: string) => void
  minCount?: number
  maxCount?: number
  title?: string
  hint?: string
}

export default function CustomSymbolPicker({
  market,
  value,
  onChange,
  watchlist,
  knownNames,
  onResolveName,
  minCount = 2,
  maxCount = 20,
  title,
  hint,
}: Props) {
  const [query, setQuery] = useState('')
  const [results, setResults] = useState<Instrument[]>([])
  const [searching, setSearching] = useState(false)
  const [searchedOnce, setSearchedOnce] = useState(false)
  const [searchErr, setSearchErr] = useState('')
  const [feedback, setFeedback] = useState('')

  const selected = useMemo(() => parseCustomSymbols(value, maxCount), [value, maxCount])
  const selectedSet = useMemo(() => new Set(selected), [selected])
  const marketWatch = useMemo(
    () => watchlist.filter((w) => w.market === market),
    [watchlist, market],
  )

  const nameOf = (sym: string): string => {
    const key = sym.toUpperCase()
    const known = knownNames?.[key]
    if (known && known !== key) return known
    const wHit = marketWatch.find((w) => w.symbol.toUpperCase() === key)
    if (wHit?.name && wHit.name !== key) return wHit.name
    const rHit = results.find((r) => r.symbol.toUpperCase() === key)
    if (rHit?.name && rHit.name !== key) return rHit.name
    return ''
  }

  useEffect(() => {
    const q = query.trim()
    // Skip remote search if user pasted multiple comma-separated tickers
    if (!q || q.includes(',') || q.includes(';')) {
      setResults([])
      setSearching(false)
      setSearchedOnce(false)
      setSearchErr('')
      return
    }
    let alive = true
    setSearching(true)
    setSearchErr('')
    const ql = q.toLowerCase()
    const localHits: Instrument[] = marketWatch
      .filter((w) => w.symbol.toLowerCase().includes(ql) || w.name.toLowerCase().includes(ql))
      .slice(0, 5)
      .map((w) => ({ market, symbol: w.symbol, name: w.name, exchange: '', english_name: '' }))
    if (localHits.length > 0) setResults(localHits)

    const timer = window.setTimeout(() => {
      marketApi
        .search(market, q)
        .then((r) => {
          if (!alive) return
          const remote = (r.items ?? []).slice(0, 8)
          if (remote.length > 0) {
            setResults(remote)
          } else {
            setResults(localHits)
          }
          setSearchedOnce(true)
        })
        .catch(() => {
          if (!alive) return
          setResults(localHits)
          setSearchedOnce(true)
          if (localHits.length === 0) {
            setSearchErr('종목 검색 서버 응답이 지연되고 있습니다. 티커/코드를 직접 입력하고 [+ 추가]를 눌러 추가할 수 있습니다.')
          }
        })
        .finally(() => {
          if (alive) setSearching(false)
        })
    }, 200)
    return () => {
      alive = false
      window.clearTimeout(timer)
    }
  }, [market, query, marketWatch])

  const handleToggle = (sym: string, name?: string) => {
    const upper = sym.trim().toUpperCase()
    setFeedback('')
    if (!selectedSet.has(upper) && selected.length >= maxCount) {
      setFeedback(`최대 ${maxCount}개까지 선택할 수 있습니다.`)
      return
    }
    if (name && name !== upper) onResolveName?.(upper, name)
    onChange(toggleCustomSymbol(value, upper, maxCount))
  }

  const handleAddFromInput = () => {
    const raw = query.trim()
    if (!raw) return
    setFeedback('')
    // If single query doesn't look like a raw ticker but search found a top match, pick the top match
    const parts = raw.split(/[\s,;]+/).filter(Boolean)
    if (parts.length === 1 && results.length > 0) {
      const exact = results.find((r) => r.symbol.toUpperCase() === parts[0].toUpperCase())
      const picked = exact ?? results[0]
      if (!selectedSet.has(picked.symbol.toUpperCase())) {
        handleToggle(picked.symbol, picked.name)
      }
      setQuery('')
      setResults([])
      return
    }
    const res = addCustomSymbols(value, parts, market, maxCount)
    onChange(res.next)
    if (res.invalid.length > 0) {
      setFeedback(
        `${market === 'KR' ? '국내 6자리 숫자 코드' : '미국 영문 티커'} 형식이 아닙니다: ${res.invalid.join(', ')}`,
      )
    } else if (res.capped) {
      setFeedback(`최대 ${maxCount}개까지만 담겼습니다.`)
    }
    if (res.added.length > 0) {
      setQuery('')
      setResults([])
    }
  }

  const handleAddAllWatchlist = () => {
    setFeedback('')
    const syms = marketWatch.map((w) => w.symbol)
    for (const w of marketWatch) {
      if (w.name && w.name !== w.symbol) onResolveName?.(w.symbol.toUpperCase(), w.name)
    }
    const res = addCustomSymbols(value, syms, market, maxCount)
    onChange(res.next)
    if (res.capped) setFeedback(`관심종목 중 최대 ${maxCount}개까지만 담았습니다.`)
  }

  const tooFew = selected.length < minCount

  return (
    <div className="custom-picker">
      <div className="custom-picker-head">
        <div className="custom-picker-title">
          <b>{title ?? `종목 직접 선택 (${minCount}~${maxCount}개)`}</b>
          <span className={`custom-picker-count ${tooFew ? 'warn' : 'ok'}`}>
            {selected.length} / {maxCount}개
          </span>
        </div>
        <div className="custom-picker-actions">
          {marketWatch.length > 0 && (
            <button
              type="button"
              className="link small"
              title="내 관심종목 전체를 후보군에 한 번에 추가합니다"
              onClick={handleAddAllWatchlist}
            >
              ⭐ 관심종목 전체 담기
            </button>
          )}
          {selected.length > 0 && (
            <button
              type="button"
              className="link small danger-link"
              title="선택한 종목을 모두 비웁니다"
              onClick={() => {
                onChange('')
                setFeedback('')
              }}
            >
              비우기
            </button>
          )}
        </div>
      </div>

      {hint && <p className="muted small" style={{ margin: 0 }}>{hint}</p>}

      <div className="custom-picker-search">
        <input
          value={query}
          onChange={(e) => {
            setQuery(e.target.value)
            setFeedback('')
          }}
          onKeyDown={(e) => {
            if (e.key === 'Enter') {
              e.preventDefault()
              handleAddFromInput()
            }
          }}
          placeholder={
            market === 'KR'
              ? '종목명·코드 검색 또는 붙여넣기 (예: 삼성전자, SK하이닉스, 005930)'
              : '종목명·티커 검색 또는 붙여넣기 (예: 엔비디아, NVDA, TSLA, PLTR)'
          }
        />
        <button
          type="button"
          className="small"
          disabled={!query.trim()}
          title="입력한 종목 코드(쉼표 구분 가능) 또는 첫 번째 검색 결과를 추가합니다"
          onClick={handleAddFromInput}
        >
          + 추가
        </button>
      </div>

      {(searching || results.length > 0 || (searchedOnce && query.trim() && !query.includes(',') && !query.includes(';'))) && (
        <div className="custom-picker-results" role="listbox" aria-label="종목 검색 결과">
          {searching && results.length === 0 && (
            <div className="muted small" style={{ padding: '6px 8px' }}>검색 중…</div>
          )}
          {results.map((it) => {
            const sym = it.symbol.toUpperCase()
            const picked = selectedSet.has(sym)
            return (
              <button
                key={sym}
                type="button"
                className={`custom-picker-res-item ${picked ? 'picked' : ''}`}
                onClick={() => {
                  handleToggle(sym, it.name)
                  setQuery('')
                  setResults([])
                }}
              >
                <span className="custom-picker-res-main">
                  <b>{it.name}</b>
                  <span className="muted small">{sym}{it.exchange ? ` · ${it.exchange}` : ''}</span>
                </span>
                <span className="custom-picker-res-state">
                  {picked ? '✓ 선택됨 (해제)' : '+ 담기'}
                </span>
              </button>
            )
          })}
          {!searching && results.length === 0 && searchedOnce && (
            <div className="muted small" style={{ padding: '7px 10px' }}>
              {searchErr || `검색 결과가 없습니다. 종목 코드(${query.trim().toUpperCase()})를 알고 계시면 오른쪽 [+ 추가]를 눌러 바로 담을 수 있습니다.`}
            </div>
          )}
        </div>
      )}

      {feedback && <p className="error small" style={{ margin: 0 }}>{feedback}</p>}

      {marketWatch.length > 0 && (
        <div className="custom-picker-watch">
          <span className="muted small">⭐ 내 관심종목 클릭 선택:</span>
          <div className="locked-chips">
            {marketWatch.map((w) => {
              const sym = w.symbol.toUpperCase()
              const picked = selectedSet.has(sym)
              return (
                <button
                  key={sym}
                  type="button"
                  className={`picker-toggle-chip ${picked ? 'active' : ''}`}
                  title={picked ? `${w.name} (${sym}) 선택 해제` : `${w.name} (${sym}) 후보에 추가`}
                  onClick={() => handleToggle(sym, w.name)}
                >
                  {picked ? '✓ ' : '+ '}
                  {w.name && w.name !== sym ? `${w.name} (${sym})` : sym}
                </button>
              )
            })}
          </div>
        </div>
      )}

      <div className="custom-picker-selected">
        {selected.length > 0 ? (
          <div className="locked-chips">
            {selected.map((sym) => {
              const nm = nameOf(sym)
              return (
                <span key={sym} className="locked-chip">
                  {nm ? `${nm} (${sym})` : sym}
                  <button
                    type="button"
                    className="locked-chip-x"
                    aria-label={`${sym} 제거`}
                    title={`${sym} 제거`}
                    onClick={() => onChange(formatCustomSymbols(selected.filter((s) => s !== sym)))}
                  >
                    ×
                  </button>
                </span>
              )
            })}
          </div>
        ) : (
          <p className="muted small" style={{ margin: 0 }}>
            아직 선택한 종목이 없습니다. 위에서 종목명을 검색하거나 관심종목을 클릭해 최소 {minCount}개를 골라 주세요.
          </p>
        )}
      </div>
    </div>
  )
}
