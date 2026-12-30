import MarkdownIt, { type Token } from 'markdown-it'
import hljs from 'highlight.js/lib/common'
import { texts } from './texts'
import { iconSvg } from './components/ui/icons'

// Agent answers are not trusted: `html: false` shows HTML in them as text, and markdown-it's own
// link check drops javascript:, vbscript:, file: and data: links.
const md = new MarkdownIt({ html: false, linkify: true, breaks: true })
const esc = md.utils.escapeHtml

/** Not highlightAuto: too slow to redo while an answer streams. */
export function highlightCode(content: string, lang: string): string {
  if (lang && hljs.getLanguage(lang)) {
    return hljs.highlight(content, { language: lang, ignoreIllegals: true }).value
  }
  return esc(content)
}

export interface MdEnv {
  sourceLines?: boolean
}

export function markSourceLine(token: Token): void {
  if (token.block && token.type !== 'inline' && token.nesting !== -1 && token.map) {
    token.attrSet('data-source-line', String(token.map[0] + 1))
  }
}

md.core.ruler.push('source_lines', (state) => {
  if ((state.env as MdEnv | undefined)?.sourceLines) state.tokens.forEach(markSourceLine)
})

md.renderer.rules.fence = (tokens, idx) => {
  const token = tokens[idx]!
  const lang = md.utils.unescapeAll(token.info).trim().split(/\s+/)[0] ?? ''
  const at = token.attrGet('data-source-line')
  const line = at === null ? '' : ` data-source-line="${at}"`
  return (
    `<div class="code-block"${line}><div class="code-head"><span class="code-lang">${esc(lang || 'code')}</span>` +
    `<button type="button" class="copy-btn" data-copy aria-label="${esc(texts.copyCode)}">` +
    `${iconSvg('copy')}<span>${esc(texts.copyCode)}</span></button></div>` +
    `<pre><code class="hljs">${highlightCode(token.content, lang)}</code></pre></div>`
  )
}

// Links open in a new tab, without giving that page a handle on this one.
md.renderer.rules.link_open = (tokens, idx, options, _env, self) => {
  const token = tokens[idx]!
  token.attrSet('target', '_blank')
  token.attrSet('rel', 'noopener noreferrer')
  return self.renderToken(tokens, idx, options)
}

// An agent wrote the answer: an <img> from another site would make the browser reach that site as
// soon as the answer shows. The CSP lets such images load, for Markdown files.
const defaultImage = md.renderer.rules.image!
md.renderer.rules.image = (tokens, idx, options, env, self) => {
  const token = tokens[idx]!
  const src = String(token.attrGet('src') ?? '')
  const hasScheme = /^[a-z][a-z0-9+.-]*:/i.test(src)
  if (!hasScheme && !src.startsWith('//')) return defaultImage(tokens, idx, options, env, self)
  const alt = self.renderInlineAsText(token.children ?? [], options, env)
  // A link inside a link would end the outer one.
  let depth = 0
  for (let i = 0; i < idx; i++) {
    if (tokens[i]!.type === 'link_open') depth++
    else if (tokens[i]!.type === 'link_close') depth--
  }
  if (depth > 0) return esc(alt || src)
  if (src.startsWith('//') || /^https?:/i.test(src)) {
    return `<a href="${esc(src)}" target="_blank" rel="noopener noreferrer">${esc(alt || src)}</a>`
  }
  return esc(alt)
}

export { md }
