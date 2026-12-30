import { computed, nextTick, onScopeDispose, ref, watch, type ComputedRef, type Ref } from 'vue'
import type { ConversationUi } from '../../conversations'
import type { Block } from './turns'

const STEP_BLOCKS = 20
const STEP_MS = 8

export function useProgressiveBlocks(opts: {
  blocks: Ref<Block[]>
  scroller: Ref<HTMLElement | null>
  keyOf: (b: Block) => string
}): {
  visible: ComputedRef<Block[]>
  reset(anchor: ConversationUi['anchor']): Promise<void>
  ensureIndex(index: number): Promise<void>
} {
  const { blocks, scroller, keyOf } = opts

  const start = ref(0)
  let startKey: string | null = null
  const visible = computed(() => blocks.value.slice(start.value))

  function setStart(index: number) {
    start.value = index
    const block = blocks.value[index]
    startKey = block ? keyOf(block) : null
  }

  let chain: Promise<void> = Promise.resolve()
  let token = 0
  function enqueue(job: () => Promise<void>): Promise<void> {
    const run = chain.then(job)
    chain = run.catch(() => undefined)
    return run
  }

  let waiting: (() => void)[] = []
  async function scrollerReady(): Promise<HTMLElement> {
    while (!scroller.value) await new Promise<void>((resolve) => waiting.push(resolve))
    return scroller.value
  }

  let filling = false

  function fillIfNear() {
    const el = scroller.value
    if (!el || filling || start.value === 0 || el.scrollTop >= el.clientHeight) return
    filling = true
    const mine = token
    void enqueue(async () => {
      let again = false
      try {
        again = await fillAbove(mine)
      } finally {
        filling = false
      }
      if (again) fillIfNear()
    })
  }

  async function fillAbove(mine: number): Promise<boolean> {
    const el = scroller.value
    if (!el || mine !== token || start.value === 0 || el.scrollTop >= el.clientHeight) return false
    const h0 = el.scrollHeight
    const t0 = el.scrollTop
    const t = performance.now()
    let added = 0
    while (start.value > 0 && added < STEP_BLOCKS) {
      start.value -= 1
      added += 1
      await nextTick()
      if (mine !== token) return false
      if (performance.now() - t >= STEP_MS) break
    }
    el.scrollTop = t0 + (el.scrollHeight - h0)
    setStart(start.value)
    await new Promise((resolve) => setTimeout(resolve, 0))
    return mine === token
  }

  function reset(anchor: ConversationUi['anchor']): Promise<void> {
    const mine = ++token
    const at = anchor === null ? -1 : blocks.value.findIndex((b) => keyOf(b) === anchor.block)
    setStart(at >= 0 ? at : Math.max(0, blocks.value.length - STEP_BLOCKS))
    const placeAt = at >= 0 ? anchor : null
    return enqueue(async () => {
      const el = await scrollerReady()
      if (mine !== token) return
      await nextTick()
      if (mine !== token) return
      if (placeAt === null) {
        while (el.scrollHeight < el.clientHeight * 2 && start.value > 0) {
          setStart(Math.max(0, start.value - STEP_BLOCKS))
          await nextTick()
          if (mine !== token) return
        }
        el.scrollTo({ top: el.scrollHeight, behavior: 'auto' })
        return
      }
      const block = el.querySelector<HTMLElement>(`[data-turn-key="${placeAt.block}"]`)
      if (block) {
        el.scrollTop +=
          block.getBoundingClientRect().top - el.getBoundingClientRect().top - placeAt.offset
      }
      fillIfNear()
    })
  }

  function ensureIndex(index: number): Promise<void> {
    const mine = token
    return enqueue(async () => {
      if (mine !== token) return
      const list = blocks.value
      let at = -1
      for (let i = 0; i < list.length && list[i].key <= index; i++) at = i
      if (at < 0 || at >= start.value) return
      const el = scroller.value
      const h0 = el?.scrollHeight ?? 0
      const t0 = el?.scrollTop ?? 0
      setStart(at)
      await nextTick()
      if (el && mine === token) el.scrollTop = t0 + (el.scrollHeight - h0)
    })
  }

  watch(blocks, (list) => {
    if (list.length === 0) {
      start.value = 0
      startKey = null
      return
    }
    const at = startKey === null ? -1 : list.findIndex((b) => keyOf(b) === startKey)
    if (at >= 0) start.value = at
    else void reset(null)
  })

  const onScroll = () => fillIfNear()
  let listened: HTMLElement | null = null
  watch(
    scroller,
    (el) => {
      listened?.removeEventListener('scroll', onScroll)
      listened = el
      if (!el) return
      el.addEventListener('scroll', onScroll, { passive: true })
      const ready = waiting
      waiting = []
      for (const resolve of ready) resolve()
    },
    { immediate: true, flush: 'sync' },
  )
  onScopeDispose(() => {
    listened?.removeEventListener('scroll', onScroll)
    listened = null
    waiting = []
  })

  return { visible, reset, ensureIndex }
}
