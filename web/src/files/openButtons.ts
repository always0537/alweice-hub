// The Open file buttons of a conversation's changed files and tool cards (PRD-37 C7): a button
// takes its place as soon as its path could be a file on the conversation's machine, and shows
// once that file is found to exist, so nothing moves when it does. Its element is checked when it
// comes on screen; what it was found to be is kept while the component is shown.
import { computed, inject, onBeforeUnmount, onMounted, reactive, watch } from 'vue'
import type { MachineId } from '../api'
import { partKey } from '../workspace/partContext'
import { openFile } from '../workspace/tabs'
import type { StatItem } from './api'
import { pathKey } from './path'
import {
  checkPath,
  knownPath,
  linksOn,
  resolvePath,
  useConversationPaths,
  visibilityWatcher,
} from './pathLinks'

type Target = { m: MachineId; abs: string; key: string }

/**
 * `paths`: the path of each button (`null` for none); `elements`: the element whose showing
 * checks it, in the same order, read once they are drawn. `changed`: something whose change may
 * have made a missing file exist (a tool call's result), which asks about the missing ones again.
 */
export function useOpenButtons(
  paths: () => (string | null)[],
  elements: () => Element[],
  changed?: () => unknown,
) {
  const ctx = useConversationPaths()
  const part = inject(partKey, null)
  const on = computed(() => ctx !== null && linksOn(ctx.value.machine))
  const watcher = ctx ? visibilityWatcher() : null
  const memo = reactive(new Map<string, StatItem>())
  const watched = new Set<Element>()
  /** Paths whose check failed: tried again only once they come back on screen. */
  const failed = new Set<string>()
  /** Bumped by `changed`: a missing answer to a check sent before it may be out of date. */
  let epoch = 0
  let gone = false

  function targetOf(path: string | null): Target | null {
    if (!ctx || !on.value || !path) return null
    const { machine: m, cwd } = ctx.value
    const abs = resolvePath(m, cwd, path)
    return abs === null ? null : { m, abs, key: pathKey(m, abs) }
  }

  function forget(el: Element) {
    watched.delete(el)
    watcher?.unobserve(el)
  }

  async function check(el: Element, t: Target) {
    forget(el)
    const at = epoch
    const item = await checkPath(t.m, t.abs)
    if (gone) return
    if (item === null) {
      failed.add(t.key)
      if (el.isConnected && on.value) observe(el, t, true)
      return
    }
    failed.delete(t.key)
    if (item.kind === 'missing' && at !== epoch) {
      if (el.isConnected && on.value) observe(el, t)
      return
    }
    memo.set(t.key, item)
  }

  function observe(el: Element, t: Target, afterLeaving = false) {
    watched.add(el)
    watcher?.observe(el, () => void check(el, t), { afterLeaving })
  }

  function refresh() {
    for (const el of [...watched]) forget(el)
    if (!ctx || !on.value) return
    const ps = paths()
    const els = elements()
    ps.forEach((path, i) => {
      const t = targetOf(path)
      const el = els[i]
      if (!t || !el || memo.has(t.key)) return
      const item = knownPath(t.m, t.abs)
      if (item) memo.set(t.key, item)
      else observe(el, t, failed.has(t.key))
    })
  }

  if (ctx) {
    onMounted(refresh)
    watch([paths, on, () => ctx.value.machine, () => ctx.value.cwd], refresh, {
      flush: 'post',
      deep: true,
    })
    if (changed) {
      watch(
        changed,
        () => {
          epoch++
          for (const [key, item] of memo) if (item.kind === 'missing') memo.delete(key)
          refresh()
        },
        { flush: 'post' },
      )
    }
  }
  onBeforeUnmount(() => {
    gone = true
    watcher?.stop()
  })

  return {
    /** Whether `path` gets a button: in a conversation whose machine's files can be read. */
    openable: (path: string | null) => targetOf(path) !== null,
    /** Whether `path` was found to be a file: its button shows. */
    exists(path: string | null) {
      const t = targetOf(path)
      return t !== null && memo.get(t.key)?.kind === 'file'
    },
    open(path: string | null) {
      const t = targetOf(path)
      const item = t && memo.get(t.key)
      if (t && item?.kind === 'file') openFile(t.m, item.path, undefined, part?.value)
    },
  }
}
