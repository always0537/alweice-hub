// The shared clock: it moves every interval, stops when its component goes, does not run while
// its interval is null, and follows an interval that changes.
import { afterEach, describe, expect, it, vi } from 'vitest'
import { mount } from '@vue/test-utils'
import { defineComponent, h, nextTick, ref, type Ref } from 'vue'
import { useNow } from '../src/now'

afterEach(() => {
  vi.useRealTimers()
})

/** Mounts a component that calls useNow(interval) and hands its clock out. */
function clockOf(interval: number | null | Ref<number | null>) {
  let now = ref(0)
  const wrapper = mount(
    defineComponent({
      setup() {
        now = useNow(interval)
        return () => h('span', String(now.value))
      },
    }),
  )
  return { wrapper, now }
}

describe('useNow', () => {
  it('useNow ticks, stops and follows its interval', async () => {
    vi.useFakeTimers({ toFake: ['Date', 'setInterval', 'clearInterval'] })
    vi.setSystemTime(1_000_000)

    // A number: moved to the current time every interval.
    const fixed = clockOf(1000)
    expect(fixed.now.value).toBe(1_000_000)
    vi.advanceTimersByTime(999)
    expect(fixed.now.value).toBe(1_000_000)
    vi.advanceTimersByTime(1)
    expect(fixed.now.value).toBe(1_001_000)
    vi.advanceTimersByTime(1000)
    expect(fixed.now.value).toBe(1_002_000)
    // Its component gone, the timer is cleared.
    fixed.wrapper.unmount()
    expect(vi.getTimerCount()).toBe(0)
    vi.advanceTimersByTime(5000)
    expect(fixed.now.value).toBe(1_002_000)

    // Null: never moved.
    const idle = clockOf(null)
    const at = Date.now()
    expect(idle.now.value).toBe(at)
    expect(vi.getTimerCount()).toBe(0)
    vi.advanceTimersByTime(5000)
    expect(idle.now.value).toBe(at)
    idle.wrapper.unmount()

    // A ref: switched on, it shows the current time at once, then moves every second.
    const interval = ref<number | null>(null)
    const followed = clockOf(interval)
    const start = Date.now()
    vi.advanceTimersByTime(3000)
    expect(followed.now.value).toBe(start)
    interval.value = 1000
    await nextTick()
    expect(followed.now.value).toBe(start + 3000)
    vi.advanceTimersByTime(1000)
    expect(followed.now.value).toBe(start + 4000)
    // Switched off again: stopped.
    interval.value = null
    await nextTick()
    expect(vi.getTimerCount()).toBe(0)
    vi.advanceTimersByTime(3000)
    expect(followed.now.value).toBe(start + 4000)
    followed.wrapper.unmount()
  })
})
