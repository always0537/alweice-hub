<script setup lang="ts">
// Only this component, MarkdownViewer (sanitized with DOMPurify) and Icon may use v-html.
import { computed, inject, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import type { StatItem } from '../../files/api'
import { openFolderLink } from '../../files/extraPanes'
import { closeTransfers } from '../../files/transfersView'
import { pathKey } from '../../files/path'
import {
  checkPath,
  knownPath,
  linksOn,
  pathCandidate,
  resolvePath,
  useConversationPaths,
  visibilityWatcher,
} from '../../files/pathLinks'
import { md } from '../../markdown'
import { texts } from '../../texts'
import { COPY_RESET_MS, copyText } from '../../useCopy'
import { partKey } from '../../workspace/partContext'
import { openFile } from '../../workspace/tabs'

const props = defineProps<{ text: string; streaming?: boolean; sourceLines?: boolean }>()
const html = computed(() => md.render(props.text, { sourceLines: props.sourceLines }))

const resets = new Map<HTMLButtonElement, ReturnType<typeof setTimeout>>()
let gone = false
onBeforeUnmount(() => {
  gone = true
  for (const t of resets.values()) clearTimeout(t)
})

const root = ref<HTMLElement | null>(null)
const ctx = useConversationPaths()
const part = inject(partKey, null)
const on = computed(() => ctx !== null && linksOn(ctx.value.machine))
const watcher = ctx ? visibilityWatcher() : null
const memo = new Map<string, StatItem>()
type Named = { key: string; path: string; line?: number }
const info = new WeakMap<Element, Named>()
const watched = new Set<Element>()
const failed = new Set<string>()
onBeforeUnmount(() => watcher?.stop())

const LINK_ATTRS = { role: 'link', tabindex: '0', 'data-test': 'path-link' }

function link(el: Element, item: StatItem) {
  if (item.kind === 'missing') return
  el.classList.add('path-link')
  for (const [k, v] of Object.entries(LINK_ATTRS)) el.setAttribute(k, v)
}

function unlink(el: Element) {
  el.classList.remove('path-link')
  for (const k of Object.keys(LINK_ATTRS)) el.removeAttribute(k)
}

function forget(el: Element) {
  watched.delete(el)
  watcher?.unobserve(el)
}

function watchFor(el: Element, afterLeaving = false) {
  watched.add(el)
  watcher?.observe(el, () => void check(el), { afterLeaving })
}

async function check(el: Element) {
  const named = info.get(el)
  if (!ctx || !named) return
  forget(el)
  const m = ctx.value.machine
  const item = await checkPath(m, named.path)
  if (gone) return
  if (item === null) {
    failed.add(named.key)
    if (el.isConnected && on.value && ctx.value.machine === m) watchFor(el, true)
    return
  }
  failed.delete(named.key)
  memo.set(named.key, item)
  if (!on.value || !root.value) return
  for (const code of root.value.querySelectorAll('code')) {
    if (info.get(code)?.key === named.key) link(code, item)
  }
}

function scan() {
  for (const el of watched) watcher?.unobserve(el)
  watched.clear()
  const box = root.value
  if (!ctx || !box) return
  if (!on.value) {
    for (const el of box.querySelectorAll('code.path-link')) unlink(el)
    return
  }
  const { machine: m, cwd } = ctx.value
  for (const el of box.querySelectorAll('code')) {
    if (el.closest('pre, a')) continue
    const c = pathCandidate(el.textContent ?? '')
    if (!c) continue
    const abs = resolvePath(m, cwd, c.path)
    if (abs === null) continue
    const key = pathKey(m, abs)
    info.set(el, c.line === undefined ? { key, path: abs } : { key, path: abs, line: c.line })
    let item = memo.get(key) ?? null
    if (!item) {
      item = knownPath(m, abs)
      if (item) memo.set(key, item)
    }
    if (item) link(el, item)
    else watchFor(el, failed.has(key))
  }
}

if (ctx) {
  onMounted(scan)
  watch([html, on, () => ctx.value.machine, () => ctx.value.cwd], scan, { flush: 'post' })
}

function follow(el: Element): boolean {
  const named = info.get(el)
  if (!ctx || !on.value || !named) return false
  const item = memo.get(named.key)
  const m = ctx.value.machine
  if (item?.kind === 'dir') {
    closeTransfers()
    openFolderLink(m, item.path)
  } else if (item?.kind === 'file') openFile(m, item.path, named.line, part?.value)
  else return false
  return true
}

async function onClick(e: MouseEvent) {
  const target = e.target as Element
  const btn = target.closest<HTMLButtonElement>('[data-copy]')
  const label = btn?.querySelector('span')
  if (!btn || !label) {
    const pathLink = target.closest('code.path-link')
    if (pathLink) follow(pathLink)
    return
  }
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

function onKeydown(e: KeyboardEvent) {
  if (e.key !== 'Enter') return
  const target = e.target as Element
  if (target.matches('code.path-link') && follow(target)) e.preventDefault()
}
</script>

<template>
  <div :class="{ 'is-streaming': streaming }">
    <div
      ref="root"
      class="md"
      data-find
      @click="onClick"
      @keydown="onKeydown"
      v-html="html"
    />
  </div>
</template>
