import { changeAlerts, decodeAlerts, type AlertChange } from './priceAlerts'

const STORE = 'rules'

function openDatabase(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const open = indexedDB.open('mighty-trade-alerts', 1)
    let blocked = false
    open.onupgradeneeded = () => {
      if (!open.result.objectStoreNames.contains(STORE)) open.result.createObjectStore(STORE)
    }
    open.onerror = () => reject(open.error)
    open.onblocked = () => {
      blocked = true
      reject(new Error('저장 공간을 열 수 없습니다.'))
    }
    open.onsuccess = () => {
      if (blocked) open.result.close()
      else resolve(open.result)
    }
  })
}

type Outcome = ReturnType<typeof changeAlerts> & { changed: boolean }

/** Read and consume each crossing in one transaction. Only the winning tab may display the notification. */
export async function transactAlerts(owner: string, change: AlertChange): Promise<Outcome> {
  const db = await openDatabase()
  try {
    return await new Promise<Outcome>((resolve, reject) => {
      const tx = db.transaction(STORE, change.kind === 'read' ? 'readonly' : 'readwrite')
      let result: Outcome | undefined
      const store = tx.objectStore(STORE)
      const read = store.get(owner)
      read.onsuccess = () => {
        try {
          const current = decodeAlerts(owner, read.result)
          const next = changeAlerts(current, change)
          const changed = current !== next.items
          if (changed) store.put({ owner, items: next.items }, owner)
          result = { ...next, changed }
        } catch (err) {
          reject(err)
          tx.abort()
        }
      }
      tx.oncomplete = () => result ? resolve(result) : reject(new Error('저장 결과를 확인할 수 없습니다.'))
      tx.onabort = () => reject(tx.error)
    })
  } finally {
    db.close()
  }
}
