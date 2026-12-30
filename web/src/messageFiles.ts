// Agents keep this form, and the core takes these lines out of titles (`session/prompt.rs`).

const LINE = /^\[File: ((?:[A-Za-z]:[\\/]|\\\\|\/)[^\n]*)\]$/

export function withFiles(typed: string, paths: readonly string[]): string {
  if (paths.length === 0) return typed
  const lines = paths.map((path) => `[File: ${path}]`).join('\n')
  return typed === '' ? lines : `${typed}\n\n${lines}`
}

export function splitFiles(text: string): { typed: string; paths: string[] } {
  const lines = text.split('\n')
  const paths: string[] = []
  for (;;) {
    const path = LINE.exec(lines.at(-1) ?? '')?.[1]
    if (path === undefined) break
    paths.unshift(path)
    lines.pop()
  }
  if (paths.length > 0 && lines.at(-1) === '') lines.pop()
  return { typed: lines.join('\n'), paths }
}

/** On Linux a name may have a `\` in it. */
export function fileNameOf(path: string): string {
  const names = path.split(path.startsWith('/') ? '/' : /[\\/]/).filter((n) => n !== '')
  return names.at(-1) ?? path
}
