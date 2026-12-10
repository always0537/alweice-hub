// The Markdown renderer for agent answers, shared by the Markdown component (which shows it) and
// the conversation's search (which reads the same text out of it).
import MarkdownIt from 'markdown-it'
import hljs from 'highlight.js/lib/common'
import { texts } from './texts'
import { iconSvg } from './components/ui/icons'

// Agent answers are not trusted. html: false shows HTML in them as text, and markdown-it's own
// link check (kept) drops javascript:, vbscript:, file: and data: links. breaks: true renders
// newlines the way a terminal does; agents write for terminals.
const md = new MarkdownIt({ html: false, linkify: true, breaks: true })
const esc = md.utils.escapeHtml

/** A code block's body as HTML: highlighted when it names a language highlight.js knows,
 *  otherwise escaped. Never guessed with highlightAuto: too slow to redo while an answer streams. */
function codeHtml(content: string, lang: string): string {
  if (lang && hljs.getLanguage(lang)) {
    return hljs.highlight(content, { language: lang, ignoreIllegals: true }).value
  }
  return esc(content)
}

md.renderer.rules.fence = (tokens, idx) => {
  const token = tokens[idx]!
  const lang = md.utils.unescapeAll(token.info).trim().split(/\s+/)[0] ?? ''
  return (
    `<div class="code-block"><div class="code-head"><span class="code-lang">${esc(lang || 'code')}</span>` +
    `<button type="button" class="copy-btn" data-copy aria-label="${esc(texts.copyCode)}">` +
    `${iconSvg('copy')}<span>${esc(texts.copyCode)}</span></button></div>` +
    `<pre><code class="hljs">${codeHtml(token.content, lang)}</code></pre></div>`
  )
}

// Links open in a new tab, without giving that page a handle on this one.
md.renderer.rules.link_open = (tokens, idx, options, _env, self) => {
  const token = tokens[idx]!
  token.attrSet('target', '_blank')
  token.attrSet('rel', 'noopener noreferrer')
  return self.renderToken(tokens, idx, options)
}

export { md }
