type Cell = string | number | null | undefined

export function csvCell(value: Cell) {
  if (value == null) return ''
  if (typeof value === 'number') return Number.isFinite(value) ? String(value) : ''
  // Treat user and third-party text as a single cell, including leading spaces and fullwidth signs.
  const line = value.replace(/[\p{Cc}\p{Cf}\u2028\u2029]/gu, ' ')
  const text = /^[=+@-]/.test(line.normalize('NFKC').trimStart()) ? "'" + line : line
  return /[",;]/.test(text) ? `"${text.replace(/"/g, '""')}"` : text
}

export function csvTable(rows: readonly (readonly Cell[])[]) {
  return '\uFEFF' + rows.map(row => row.map(csvCell).join(',')).join('\r\n')
}

export function downloadCsv(filename: string, csv: string) {
  const url = URL.createObjectURL(new Blob([csv], { type: 'text/csv;charset=utf-8;' }))
  const link = document.createElement('a')
  link.href = url
  link.download = filename
  document.body.appendChild(link)
  try {
    link.click()
  } finally {
    link.remove()
    window.setTimeout(() => URL.revokeObjectURL(url), 1000)
  }
}
