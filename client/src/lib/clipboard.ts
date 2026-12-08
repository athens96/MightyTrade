/**
 * Copies text to the clipboard safely across HTTPS and non-HTTPS (LAN/localhost) origins.
 * Uses `navigator.clipboard.writeText` first and falls back to a hidden textarea + `execCommand('copy')`.
 * Returns `true` only when copy genuinely succeeded so callers never show false "Copied" feedback.
 */
export async function copyTextSafely(text: string): Promise<boolean> {
  if (!text) return false
  try {
    if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(text)
      return true
    }
  } catch {
    // Fall through to execCommand fallback
  }
  if (typeof document === 'undefined' || !document.body) return false
  const ta = document.createElement('textarea')
  ta.value = text
  ta.setAttribute('readonly', '')
  ta.style.position = 'fixed'
  ta.style.left = '-9999px'
  ta.style.opacity = '0'
  document.body.appendChild(ta)
  ta.select()
  let ok = false
  try {
    ok = typeof document.execCommand === 'function' && document.execCommand('copy')
  } catch {
    ok = false
  } finally {
    document.body.removeChild(ta)
  }
  return ok
}
