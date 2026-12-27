// Markdown files shown in a file tab, laid out the way GitHub shows them. Unlike an agent's answer,
// a file may hold HTML: it is rendered, then everything not on an allow list is taken out (the
// file's author is not trusted). Pictures and links relative to the file are worked out against
// its folder on its machine. Also the rules that keep the view in place when the file changes.
import createDOMPurify from 'dompurify'
import MarkdownIt, { type Token } from 'markdown-it'
import type { MachineId } from '../api'
import { highlightCode, markSourceLine } from '../markdown'
import { rawUrl } from './api'
import { joinPath } from './path'

/** The file's machine, and the folder its relative pictures and links start from. */
export interface MdContext {
  machine: MachineId
  dir: string
}

// A single newline does not break the line, unlike in answers (breaks: true): Markdown files are
// written for GitHub, which joins such lines too.
const md = new MarkdownIt({ html: true, linkify: true, breaks: false })

/** A heading's id as GitHub makes it from its text, before the `user-content-` prefix. */
export function slugify(text: string): string {
  return text
    .toLowerCase()
    .replace(/[^\p{L}\p{N}\p{M}\s_-]/gu, '')
    .replace(/\s/g, '-')
}

/** The text a heading shows, without its markup. */
function plainText(inline: Token | undefined): string {
  let out = ''
  for (const t of inline?.children ?? []) {
    if (t.type === 'text' || t.type === 'code_inline') out += t.content
    else if (t.type === 'image') out += plainText(t)
  }
  return out
}

const ALIGN = /^text-align:(left|center|right)$/

md.core.ruler.push('file_attrs', (state) => {
  const used = new Set<string>()
  const tokens = state.tokens
  tokens.forEach((token, i) => {
    markSourceLine(token)
    if (token.type === 'heading_open') {
      const base = slugify(plainText(tokens[i + 1]))
      if (base === '') return
      let slug = base
      for (let n = 1; used.has(slug); n++) slug = `${base}-${n}`
      used.add(slug)
      token.attrSet('id', slug)
    }
    if (token.type === 'th_open' || token.type === 'td_open') {
      const style = token.attrGet('style')
      const align = typeof style === 'string' ? ALIGN.exec(style) : null
      if (style !== null) {
        token.attrs = (token.attrs ?? []).filter(([name]) => name !== 'style')
        if (align) token.attrSet('align', align[1]!)
      }
    }
  })
})

md.renderer.rules.fence = (tokens, idx) => {
  const token = tokens[idx]!
  const lang = md.utils.unescapeAll(token.info).trim().split(/\s+/)[0] ?? ''
  const line = token.map ? ` data-source-line="${token.map[0] + 1}"` : ''
  return `<pre${line}><code class="hljs">${highlightCode(token.content, lang)}</code></pre>\n`
}

const SCHEME = /^[a-z][a-z0-9+.-]*:/i
const WEB = /^(https?:|\/\/)/i
const CLASS_TOKEN = /^(hljs(-[\w-]+)?|language-[\w-]+)$/

/** `url` without its query and fragment, percent-decoding undone (markdown-it encodes). */
function pathPart(url: string): string {
  const cut = url.search(/[?#]/)
  const path = cut < 0 ? url : url.slice(0, cut)
  try {
    return decodeURIComponent(path)
  } catch {
    return path
  }
}

// Two separators at the start name another computer (`\\server\share`): reading such a path
// makes Windows connect to that server and hand it the user's NTLM hash, so a path written in
// a file never may, whatever the file's machine.
const NETWORK = /^[\\/]{2}/

const CONFIG = {
  ALLOWED_TAGS: ['h1', 'h2', 'h3', 'h4', 'h5', 'h6', 'p', 'br', 'hr', 'blockquote', 'pre', 'code',
    'span', 'div', 'ul', 'ol', 'li', 'dl', 'dt', 'dd', 'table', 'thead', 'tbody', 'tr', 'th', 'td',
    'strong', 'em', 'del', 's', 'sup', 'sub', 'kbd', 'a', 'img', 'details', 'summary'],
  ALLOWED_ATTR: ['href', 'src', 'alt', 'title', 'width', 'height', 'align', 'colspan', 'rowspan',
    'open', 'id', 'name', 'class', 'data-source-line'],
  ALLOW_DATA_ATTR: false,
  // id and name get `user-content-`, so a file cannot name an element the page itself looks up.
  SANITIZE_NAMED_PROPS: true,
}

// Its own instance: hooks added to DOMPurify's default one would apply wherever else it is used.
const purify = createDOMPurify(window)
/** The file being rendered, for the hooks; set only while `renderMarkdownFile` runs. */
let ctx: MdContext | null = null

purify.addHook('uponSanitizeAttribute', (_node, data) => {
  const value = data.attrValue
  if (data.attrName === 'href') {
    if (SCHEME.test(value) && !/^(https?|mailto):/i.test(value)) data.keepAttr = false
  } else if (data.attrName === 'src') {
    if (SCHEME.test(value) && !/^(https?:|data:image\/)/i.test(value)) data.keepAttr = false
  } else if (data.attrName === 'class') {
    const kept = value.split(/\s+/).filter((c) => CLASS_TOKEN.test(c))
    if (kept.length === 0) data.keepAttr = false
    else data.attrValue = kept.join(' ')
  } else if (data.attrName === 'data-source-line') {
    if (!/^\d+$/.test(value)) data.keepAttr = false
  }
})

purify.addHook('afterSanitizeAttributes', (node) => {
  if (!(node instanceof Element)) return
  if (node.tagName === 'IMG' && ctx) {
    const src = node.getAttribute('src')
    if (src !== null && !SCHEME.test(src) && !src.startsWith('//')) {
      const path = pathPart(src)
      if (NETWORK.test(path)) node.removeAttribute('src')
      else if (path !== '') {
        node.setAttribute('src', rawUrl(ctx.machine, joinPath(ctx.machine, ctx.dir, path)))
      }
    }
  } else if (node.tagName === 'A') {
    const href = node.getAttribute('href')
    if (href !== null && WEB.test(href)) {
      node.setAttribute('target', '_blank')
      node.setAttribute('rel', 'noopener noreferrer')
    }
  }
})

/** The file's text as HTML that is safe to put in the page. */
export function renderMarkdownFile(text: string, context: MdContext): string {
  ctx = context
  try {
    return purify.sanitize(md.render(text), CONFIG)
  } finally {
    ctx = null
  }
}

export type MdLink =
  | { kind: 'external' }
  /** The id of the element gone to, prefix included. */
  | { kind: 'anchor'; id: string }
  /** The path on the file's machine, from the file's folder. */
  | { kind: 'file'; path: string }
  | { kind: 'none' }

/** What following the link `href` in a file rendered with `context` does. */
export function classifyLink(href: string, context: MdContext): MdLink {
  if (/^(https?:|mailto:|\/\/)/i.test(href)) return { kind: 'external' }
  if (href.startsWith('#')) {
    let id = href.slice(1)
    try {
      id = decodeURIComponent(id)
    } catch {
      // Kept as written.
    }
    return { kind: 'anchor', id: id.startsWith('user-content-') ? id : `user-content-${id}` }
  }
  if (href === '' || SCHEME.test(href)) return { kind: 'none' }
  const path = pathPart(href)
  if (NETWORK.test(path)) return { kind: 'none' }
  return { kind: 'file', path: joinPath(context.machine, context.dir, path) }
}

/** An element rendered from the file: the line (from 1) it starts at, and where it is, in px. */
export interface BlockBox {
  line: number
  top: number
  bottom: number
}

/** Every element in `body` that knows its line, in the order of the file, as `scroller` has it. */
export function boxesIn(scroller: HTMLElement, body: HTMLElement): BlockBox[] {
  const base = scroller.getBoundingClientRect().top - scroller.scrollTop
  return [...body.querySelectorAll<HTMLElement>('[data-source-line]')].map((el) => {
    const { top, bottom } = el.getBoundingClientRect()
    return { line: Number(el.dataset.sourceLine), top: top - base, bottom: bottom - base }
  })
}

/**
 * The element at the top of the view, and how far the view is into it. Lists, tables and quotes
 * hold elements of their own: the innermost one across the top is taken (the item, not its
 * list); between elements, the next one down.
 */
export function topAnchor(
  boxes: readonly BlockBox[],
  scrollTop: number,
): { line: number; offset: number } | null {
  let b: BlockBox | undefined
  for (const x of boxes) if (x.top <= scrollTop && x.bottom > scrollTop) b = x
  b ??= boxes.find((x) => x.bottom > scrollTop)
  return b ? { line: b.line, offset: scrollTop - b.top } : null
}

/** The last line of the file whose element starts inside the view. */
export function visibleEndLine(
  boxes: readonly BlockBox[],
  scrollTop: number,
  viewport: number,
  totalLines: number,
): number {
  const b = boxes.find((x) => x.top >= scrollTop + viewport)
  return b ? b.line - 1 : totalLines
}

/**
 * Where to scroll once the file changed and was rendered again: nowhere when every change is
 * below the view; else the element whose line was at the top is at the top again; the end when
 * the file is now shorter than that line.
 */
export function scrollAfterChange(
  prev: { scrollTop: number; anchor: { line: number; offset: number } | null; endLine: number },
  firstDiffLine: number,
  boxes: readonly BlockBox[],
  totalLines: number,
  contentHeight: number,
  viewport: number,
): number {
  const end = Math.max(0, contentHeight - viewport)
  if (firstDiffLine > prev.endLine) return Math.min(prev.scrollTop, end)
  const anchor = prev.anchor
  if (anchor && anchor.line <= totalLines) {
    let found: BlockBox | null = null
    for (const b of boxes) if (b.line <= anchor.line) found = b
    return found ? found.top + anchor.offset : 0
  }
  return end
}
