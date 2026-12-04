import { describe, expect, it } from 'vitest'
import layoutTsx from '../components/Layout.tsx?raw'

async function readLocalText(relativePath: string): Promise<string> {
  const fsMod = (await import(/* @vite-ignore */ ['node', 'fs'].join(':'))) as {
    readFileSync: (path: URL, encoding: 'utf8') => string
  }
  return fsMod.readFileSync(new URL(relativePath, import.meta.url), 'utf8')
}

describe('Mobile SPA shell & AutoTrade overflow guards (MT-34)', () => {
  it('pins the mobile app shell to 100dvh with inner main scroll and always-visible tabbar', async () => {
    const css = await readLocalText('../styles.css')
    const mobileBlockStart = css.indexOf('@media (max-width: 768px)')
    expect(mobileBlockStart).toBeGreaterThan(0)
    const mobileBlock = css.slice(mobileBlockStart)
    expect(mobileBlock).toMatch(/\.app\s*\{[^}]*height:\s*100dvh[^}]*overflow:\s*hidden/)
    expect(mobileBlock).toMatch(/main\s*\{[^}]*flex:\s*1\s+1\s+auto[^}]*overflow-y:\s*auto[^}]*overflow-x:\s*hidden/)
    expect(mobileBlock).toMatch(/\.tabbar\s*\{[^}]*flex:\s*none/)
  })

  it('prevents .autotrade-body from inheriting desktop align-items:start horizontal overflow on mobile', async () => {
    const css = await readLocalText('../styles.css')
    const mobileBlock = css.slice(css.indexOf('@media (max-width: 768px)'))
    expect(mobileBlock).toMatch(/\.autotrade-body\s*\{[^}]*flex-direction:\s*column[^}]*align-items:\s*stretch/)
    expect(mobileBlock).toMatch(/\.bot-list\s*\{[^}]*width:\s*100%[^}]*min-width:\s*0/)
    expect(mobileBlock).toMatch(/\.bot-detail\s*\{[^}]*width:\s*100%[^}]*min-width:\s*0/)
  })

  it('resets inner <main> scroll position on SPA route changes', () => {
    expect(layoutTsx).toContain('mainRef')
    expect(layoutTsx).toContain('<main ref={mainRef}>')
    expect(layoutTsx).toContain('mainRef.current?.scrollTo')
  })
})
