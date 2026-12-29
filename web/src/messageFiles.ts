// The files named in a message (PRD-70): each is a line `[File: <full path>]` at its end, which is
// all the agent gets of it. The three kinds of agent were tried with this form: it must not change
// in one place only (the core takes these lines out of titles, `session/prompt.rs`).

const LINE = /^\[File: ((?:[A-Za-z]:[\\/]|\\\\|\/)[^\n]*)\]$/

/** What was `typed`, then an empty line and a line for each of the files at `paths`. */
export function withFiles(typed: string, paths: readonly string[]): string {
  if (paths.length === 0) return typed
  const lines = paths.map((path) => `[File: ${path}]`).join('\n')
  return typed === '' ? lines : `${typed}\n\n${lines}`
}

/**
 * What was typed and the paths of the files, from a text of `withFiles`. Only the lines at the end
 * count: one like them further up is the user's own.
 */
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

/** The last name in the full `path` of any machine: on Linux a name may have a `\` in it. */
export function fileNameOf(path: string): string {
  const names = path.split(path.startsWith('/') ? '/' : /[\\/]/).filter((n) => n !== '')
  return names.at(-1) ?? path
}
