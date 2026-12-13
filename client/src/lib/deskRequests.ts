/** Keep input order and avoid a burst when several symbols are selected together. */
export async function loadInPairs<T, R>(items: T[], signal: AbortSignal, get: (item: T) => Promise<R>): Promise<R[]> {
  const results: R[] = []
  let next = 0
  async function worker() {
    while (next < items.length) {
      signal.throwIfAborted()
      const index = next++
      results[index] = await get(items[index])
    }
  }
  await Promise.all([worker(), worker()])
  signal.throwIfAborted()
  return results
}
