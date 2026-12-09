<script lang="ts">
import MarkdownIt from 'markdown-it'
import hljs from 'highlight.js/lib/common'
import { texts } from '../../texts'
import { COPY_RESET_MS, copyText } from '../../useCopy'
import { iconSvg } from './icons'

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
</script>

<script setup lang="ts">
// Markdown from an agent. Only this component and Icon may use v-html.
import { computed, onBeforeUnmount } from 'vue'

const props = defineProps<{ text: string; streaming?: boolean }>()
const html = computed(() => md.render(props.text))

// Each Copy code button's pending reset back to Copy code.
const resets = new Map<HTMLButtonElement, ReturnType<typeof setTimeout>>()
let gone = false
onBeforeUnmount(() => {
  gone = true
  for (const t of resets.values()) clearTimeout(t)
})

/** The Copy code buttons are part of the generated HTML, so clicks are handled here. */
async function onClick(e: MouseEvent) {
  const btn = (e.target as Element).closest<HTMLButtonElement>('[data-copy]')
  const label = btn?.querySelector('span')
  if (!btn || !label) return
  const code = btn.closest('.code-block')?.querySelector('pre')?.textContent ?? ''
  const ok = await copyText(code.replace(/\n$/, ''))
  if (gone) return
  label.textContent = ok ? texts.copied : texts.copyFailed
  btn.classList.toggle('is-copied', ok)
  clearTimeout(resets.get(btn))
  resets.set(
    btn,
    setTimeout(() => {
      resets.delete(btn)
      label.textContent = texts.copyCode
      btn.classList.remove('is-copied')
    }, COPY_RESET_MS),
  )
}
</script>

<template>
  <div :class="{ 'is-streaming': streaming }">
    <div class="md" @click="onClick" v-html="html" />
  </div>
</template>
