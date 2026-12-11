// A long conversation is not drawn all at once (PRD-14, ADR-14-1): first its last part (or from the
// block the reader was at to the end), then, as the reader scrolls near the top, one more part
// above, keeping the line the reader is looking at where it is. What search needs is drawn first.
// While the same conversation is shown, what has been drawn stays drawn.
import { computed, nextTick, onScopeDispose, ref, watch, type ComputedRef, type Ref } from 'vue'
import type { ConversationUi } from '../../conversations'
import type { Block } from './turns'

// How many blocks one step draws at most.
const STEP_BLOCKS = 20
// How long (ms) one part drawn above may take before the main thread is given back.
const STEP_MS = 8

export function useProgressiveBlocks(opts: {
  blocks: Ref<Block[]> // what layoutTurns made
  scroller: Ref<HTMLElement | null>
  keyOf: (b: Block) => string
}): {
  /** The blocks to draw: an unbroken tail of `blocks` (from where drawing starts to the end). */
  visible: ComputedRef<Block[]>
  /**
   * Called when another conversation is shown: with a `null` anchor, draws the last part and goes
   * to the bottom; otherwise draws from the anchor's block to the end and puts it in place.
   */
  reset(anchor: ConversationUi['anchor']): Promise<void>
  /** Makes sure the block with item `index` (and all after it) is drawn; resolves once it is. */
  ensureIndex(index: number): Promise<void>
} {
  const { blocks, scroller, keyOf } = opts

  // Where the drawn part starts in `blocks`, and the key of that block (`null` when none).
  const start = ref(0)
  let startKey: string | null = null
  const visible = computed(() => blocks.value.slice(start.value))

  function setStart(index: number) {
    start.value = index
    const block = blocks.value[index]
    startKey = block ? keyOf(block) : null
  }

  // Every reset, ensureIndex and part drawn above runs on one chain, one after the other, so no
  // two of them scroll at once. A reset bumps `token`: work queued or under way for an earlier one
  // sees it changed and stops.
  let chain: Promise<void> = Promise.resolve()
  let token = 0
  function enqueue(job: () => Promise<void>): Promise<void> {
    const run = chain.then(job)
    chain = run.catch(() => undefined)
    return run
  }

  // Those waiting for the scroller to be there.
  let waiting: (() => void)[] = []
  async function scrollerReady(): Promise<HTMLElement> {
    while (!scroller.value) await new Promise<void>((resolve) => waiting.push(resolve))
    return scroller.value
  }

  // A part drawn above is queued or under way.
  let filling = false

  /** Queues a part above when the reader is near the top and there is more above. */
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

  /**
   * Draws blocks above, one at a time, for up to `STEP_BLOCKS` blocks or `STEP_MS`, then moves the
   * scroll position by what was added above; all in one task, so the page never shows the place
   * moved. Answers whether to look again (after giving the main thread back).
   */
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
    // Set at once, so the frame that shows another conversation draws only this part.
    const at = anchor === null ? -1 : blocks.value.findIndex((b) => keyOf(b) === anchor.block)
    setStart(at >= 0 ? at : Math.max(0, blocks.value.length - STEP_BLOCKS))
    const placeAt = at >= 0 ? anchor : null
    return enqueue(async () => {
      const el = await scrollerReady()
      if (mine !== token) return
      await nextTick()
      if (mine !== token) return
      if (placeAt === null) {
        // Fill the scrolled area and one more screen, a step of blocks at a time.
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
      // A turn's key is where its first item is, and items belong to the turns in order.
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

  // New blocks at the end show by themselves (`slice`). When what comes before changed (read
  // again), the drawn part is found again by its first block's key; failing that, start over.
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

  // Scrolling near the top draws more above.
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
