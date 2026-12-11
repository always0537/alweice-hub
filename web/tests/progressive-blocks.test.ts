// Long conversations drawn a part at a time (PRD-14, ADR-14-1): the last part first (or from the
// block the reader was at), more above as the reader nears the top without moving their place,
// and what search needs drawn on asking.
import { flushPromises } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { effectScope, nextTick, ref, type EffectScope, type Ref } from 'vue'
import type { Block } from '../src/components/conversation/turns'
import { useProgressiveBlocks } from '../src/components/conversation/useProgressiveBlocks'

/** 100 blocks whose keys are 0, 2, 4, … (each turn two items long). */
const blocksOf = (n = 100) =>
  ref(Array.from({ length: n }, (_, i) => ({ type: 'turn', key: i * 2 }) as unknown as Block))
/** A scroller 500px high whose content is 100px per drawn block. */
function scrollerFor(visible: () => number) {
  const el = document.createElement('div')
  let top = 0
  Object.defineProperty(el, 'clientHeight', { value: 500, configurable: true })
  Object.defineProperty(el, 'scrollHeight', { get: () => visible() * 100, configurable: true })
  Object.defineProperty(el, 'scrollTop', {
    get: () => top,
    set: (v: number) => (top = v),
    configurable: true,
  })
  el.scrollTo = vi.fn() as never
  return el
}

/** Lets the queued work, and the yields between parts drawn above, run. */
async function drain(times = 10) {
  for (let i = 0; i < times; i++) {
    await flushPromises()
    await new Promise((resolve) => setTimeout(resolve, 0))
  }
}

let scope: EffectScope
beforeEach(() => {
  vi.spyOn(performance, 'now').mockReturnValue(0)
  scope = effectScope()
})
afterEach(() => {
  scope.stop()
  vi.restoreAllMocks()
})

/** The composable over `blocks`, with a scroller as tall as what it draws (unless one is given). */
function setUp(blocks: Ref<Block[]> = blocksOf(), given?: Ref<HTMLElement | null>) {
  let api!: ReturnType<typeof useProgressiveBlocks>
  const el = scrollerFor(() => api.visible.value.length)
  const scroller = given ?? ref<HTMLElement | null>(el)
  api = scope.run(() => useProgressiveBlocks({ blocks, scroller, keyOf: (b) => String(b.key) }))!
  const keys = () => api.visible.value.map((b) => b.key)
  return { api, el, blocks, scroller, keys }
}

describe('useProgressiveBlocks', () => {
  it('reset draws the last part and goes to the bottom', async () => {
    const { api, el, keys } = setUp()
    await api.reset(null)
    expect(keys()).toHaveLength(20)
    expect(keys()[0]).toBe(160)
    expect(el.scrollTo).toHaveBeenCalledWith({ top: 2000, behavior: 'auto' })
  })

  it('scrolling near the top draws more above and keeps the place', async () => {
    const { api, el, keys } = setUp()
    await api.reset(null)
    el.scrollTop = 100
    el.dispatchEvent(new Event('scroll'))
    await drain()
    expect(keys().length).toBeGreaterThanOrEqual(40)
    expect(el.scrollTop).toBe(100 + (el.scrollHeight - 2000))

    for (let i = 0; i < 10 && keys().length < 100; i++) {
      el.scrollTop = 100
      el.dispatchEvent(new Event('scroll'))
      await drain()
    }
    expect(keys()).toHaveLength(100)
    expect(keys()[0]).toBe(0)
  })

  it('reset with an anchor draws from it', async () => {
    const { api, el, keys } = setUp()
    el.scrollTop = 1000
    await api.reset({ block: '120', offset: 0 })
    expect(keys()[0]).toBe(120)
    expect(keys()).toHaveLength(40)

    await api.reset({ block: '999', offset: 0 })
    expect(keys()).toHaveLength(20)
    expect(keys()[0]).toBe(160)
    expect(el.scrollTo).toHaveBeenCalledWith({ top: 2000, behavior: 'auto' })
  })

  it('ensureIndex draws down from the index', async () => {
    const { api, keys } = setUp()
    await api.reset(null)
    await api.ensureIndex(3)
    expect(keys()[0]).toBe(2)
    expect(keys()).toHaveLength(99)
    await api.ensureIndex(190)
    expect(keys()).toHaveLength(99)
  })

  it('reset drops a fill not done', async () => {
    const { api, el, keys } = setUp()
    await api.reset(null)
    el.scrollTop = 100
    el.dispatchEvent(new Event('scroll'))
    await api.reset(null)
    await drain()
    expect(keys()).toHaveLength(20)
    expect(keys()[0]).toBe(160)
  })

  it('new blocks at the end show; a changed start is found by its key', async () => {
    const { api, blocks, keys } = setUp()
    await api.reset(null)

    blocks.value = [...blocks.value, { type: 'turn', key: 200 } as unknown as Block]
    await nextTick()
    expect(keys().at(-1)).toBe(200)
    expect(keys()[0]).toBe(160)

    blocks.value = blocks.value.slice(50)
    await nextTick()
    expect(keys()[0]).toBe(160)

    blocks.value = blocksOf(10).value.map((b, i) => ({ ...b, key: 1000 + i }))
    await drain()
    expect(keys()).toEqual(Array.from({ length: 10 }, (_, i) => 1000 + i))
  })

  it('reset waits for the scroller', async () => {
    const scroller = ref<HTMLElement | null>(null)
    const { api, el, keys } = setUp(blocksOf(), scroller)
    let resolved = false
    const done = api.reset(null).then(() => (resolved = true))
    await drain(2)
    expect(resolved).toBe(false)
    scroller.value = el
    await done
    expect(keys()).toHaveLength(20)
  })
})
