import { afterEach, describe, expect, it, vi } from 'vitest'
import { nextTick } from 'vue'
import { initTheme, useTheme } from '../src/theme'
import { SIDEBAR_WIDTH, clampWidth, useSidebarLayout } from '../src/useSidebarLayout'

const html = document.documentElement

afterEach(() => {
  vi.restoreAllMocks()
  localStorage.clear()
})

describe('theme', () => {
  it('theme defaults to monokai and is kept', () => {
    localStorage.clear()
    initTheme()
    expect(html.dataset.theme).toBe('monokai')
    expect(useTheme().value).toBe('monokai')

    localStorage.setItem('alweice-hub-theme', 'solarized')
    initTheme()
    expect(html.dataset.theme).toBe('monokai')

    localStorage.setItem('alweice-hub-theme', 'light')
    initTheme()
    expect(html.dataset.theme).toBe('light')
    expect(useTheme().value).toBe('light')

    // Every caller shares the one theme; setting it applies and saves it.
    expect(useTheme()).toBe(useTheme())
    useTheme().value = 'monokai'
    expect(html.dataset.theme).toBe('monokai')
    expect(localStorage.getItem('alweice-hub-theme')).toBe('monokai')
    useTheme().value = 'light'
    expect(html.dataset.theme).toBe('light')
    expect(localStorage.getItem('alweice-hub-theme')).toBe('light')
  })

  it('falls back to monokai when storage fails', () => {
    vi.spyOn(Storage.prototype, 'getItem').mockImplementation(() => {
      throw new Error('denied')
    })
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new Error('quota')
    })
    expect(() => initTheme()).not.toThrow()
    expect(html.dataset.theme).toBe('monokai')
    expect(() => (useTheme().value = 'light')).not.toThrow()
    expect(html.dataset.theme).toBe('light')
    expect(() => (useTheme().value = 'monokai')).not.toThrow()
  })
})

describe('sidebar layout', () => {
  const KEY = 'alweice-hub-sidebar'

  it('sidebar layout is kept and clamped', async () => {
    const fresh = useSidebarLayout()
    expect(fresh.width.value).toBe(280)
    expect(fresh.collapsed.value).toBe(false)

    localStorage.setItem(KEY, JSON.stringify({ width: 999 }))
    expect(useSidebarLayout().width.value).toBe(480)
    localStorage.setItem(KEY, JSON.stringify({ width: 10 }))
    expect(useSidebarLayout().width.value).toBe(220)
    localStorage.setItem(KEY, 'not json')
    expect(useSidebarLayout().width.value).toBe(SIDEBAR_WIDTH.initial)

    localStorage.clear()
    const layout = useSidebarLayout()
    layout.width.value = clampWidth(333.4)
    layout.collapsed.value = true
    await nextTick()
    expect(JSON.parse(localStorage.getItem(KEY)!)).toEqual({ width: 333, collapsed: true })
    const again = useSidebarLayout()
    expect(again.width.value).toBe(333)
    expect(again.collapsed.value).toBe(true)
  })
})
