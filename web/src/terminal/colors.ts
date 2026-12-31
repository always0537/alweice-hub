export interface TerminalColors {
  fg: string
  bg: string
  selection: string
}

export function terminalColors(): TerminalColors {
  const style = getComputedStyle(document.documentElement)
  const color = (name: string) => style.getPropertyValue(name).trim()
  return { fg: color('--text'), bg: color('--code-bg'), selection: color('--accent-tint') }
}
