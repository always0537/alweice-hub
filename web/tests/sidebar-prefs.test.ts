import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { useMachinePrefs } from '../src/components/sidebar/machinePrefs'
import { usePrefs } from '../src/components/sidebar/prefs'

const KEY = 'alweice-hub-sidebar-view'
const OLD_KEY = 'alweice-hub-folders'
const LAYOUT_KEY = 'alweice-hub-sidebar'

beforeEach(() => {
  localStorage.clear()
})

afterEach(() => {
  vi.restoreAllMocks()
})

describe('usePrefs', () => {
  it('prefs are kept', () => {
    localStorage.setItem(LAYOUT_KEY, '{"width":300}')
    const getItem = vi.spyOn(Storage.prototype, 'getItem')
    const setItem = vi.spyOn(Storage.prototype, 'setItem')

    const p = usePrefs()
    expect(p.prefs.value).toEqual({ groupBy: 'project', sortBy: 'added', collapsed: [], expanded: [] })
    p.setGroupBy('status')
    p.setSortBy('lastSent')
    p.toggle('pj:a')
    expect(localStorage.getItem(KEY)).toBe(
      '{"groupBy":"status","sortBy":"lastSent","collapsed":["pj:a"],"expanded":[]}',
    )

    const again = usePrefs()
    expect(again.prefs.value).toEqual({
      groupBy: 'status',
      sortBy: 'lastSent',
      collapsed: ['pj:a'],
      expanded: [],
    })

    again.toggle('ws:b')
    again.toggle('pj:a')
    expect(again.prefs.value.collapsed).toEqual(['ws:b'])
    again.toggle('ws:b')
    expect(again.prefs.value.collapsed).toEqual([])
    expect(usePrefs().prefs.value.collapsed).toEqual([])

    expect(getItem.mock.calls.map(([k]) => k)).not.toContain(LAYOUT_KEY)
    expect(setItem.mock.calls.map(([k]) => k)).not.toContain(LAYOUT_KEY)
    expect(localStorage.getItem(LAYOUT_KEY)).toBe('{"width":300}')
  })

  it('bad data and the old key', () => {
    localStorage.setItem(KEY, 'not json')
    expect(usePrefs().prefs.value).toEqual({ groupBy: 'project', sortBy: 'added', collapsed: [], expanded: [] })

    localStorage.setItem(KEY, '{"groupBy":"x","sortBy":"lastSent","collapsed":["a",3,null]}')
    expect(usePrefs().prefs.value).toEqual({
      groupBy: 'project',
      sortBy: 'lastSent',
      collapsed: ['a'],
      expanded: [],
    })

    for (const saved of ['{"groupBy":"status","collapsed":"pj:a"}', '{"collapsed":{"0":"a"}}']) {
      localStorage.setItem(KEY, saved)
      expect(usePrefs().prefs.value.collapsed).toEqual([])
    }
    for (const saved of ['null', '[]', '"status"', '7']) {
      localStorage.setItem(KEY, saved)
      expect(usePrefs().prefs.value).toEqual({ groupBy: 'project', sortBy: 'added', collapsed: [], expanded: [] })
    }

    localStorage.removeItem(KEY)
    localStorage.setItem(OLD_KEY, '["/w/app"]')
    expect(usePrefs().prefs.value.collapsed).toEqual([])
    expect(localStorage.getItem(OLD_KEY)).toBeNull()
    expect(localStorage.getItem(KEY)).toBeNull()

    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new Error('full')
    })
    const p = usePrefs()
    p.toggle('pj:a')
    p.setGroupBy('status')
    expect(p.prefs.value).toEqual({ groupBy: 'status', sortBy: 'added', collapsed: ['pj:a'], expanded: [] })
  })

  it('expand and keepOnly', () => {
    localStorage.setItem(
      KEY,
      '{"groupBy":"project","sortBy":"added","collapsed":["pj:a","ws:b","st:idle"]}',
    )
    const setItem = vi.spyOn(Storage.prototype, 'setItem')
    const p = usePrefs()

    p.expand(['pj:a', 'ws:x'])
    expect(p.prefs.value.collapsed).toEqual(['ws:b', 'st:idle'])
    expect(setItem).toHaveBeenCalledTimes(1)

    p.keepOnly(new Set(['st:idle']))
    expect(p.prefs.value.collapsed).toEqual(['st:idle'])
    expect(setItem).toHaveBeenCalledTimes(2)
    expect(usePrefs().prefs.value.collapsed).toEqual(['st:idle'])

    p.expand(['ws:x'])
    p.keepOnly(new Set(['st:idle', 'pj:z']))
    p.setGroupBy('project')
    p.setSortBy('added')
    expect(setItem).toHaveBeenCalledTimes(2)
    expect(p.prefs.value.collapsed).toEqual(['st:idle'])
  })

  it('folded teams are kept until their team is gone', () => {
    const p = usePrefs()
    p.toggle('tm:L1')
    p.toggle('m:a:tm:L2')
    expect(usePrefs().prefs.value.collapsed).toEqual(['tm:L1', 'm:a:tm:L2'])
    p.keepOnly(new Set(['m:a:tm:L2']))
    expect(usePrefs().prefs.value.collapsed).toEqual(['m:a:tm:L2'])
  })

  it('schedules start folded, so those unfolded are kept', () => {
    localStorage.setItem(KEY, '{"groupBy":"project","sortBy":"added","collapsed":["pj:a"]}')
    const p = usePrefs()
    expect(p.prefs.value.expanded).toEqual([])
    p.toggle('sc:/w')
    p.expand(['pj:a', 'm:a:sc:', 'sc:/w'])
    expect(usePrefs().prefs.value).toMatchObject({ collapsed: [], expanded: ['sc:/w', 'm:a:sc:'] })
    p.toggle('sc:/w')
    expect(usePrefs().prefs.value).toMatchObject({ collapsed: [], expanded: ['m:a:sc:'] })
    p.keepOnly(new Set(['sc:/w']))
    expect(usePrefs().prefs.value.expanded).toEqual([])
  })
})

describe('useMachinePrefs (PRD-33)', () => {
  const MACHINES_KEY = 'alweice-hub-sidebar-machines'

  it('collapsed machines are kept (V5)', () => {
    const p = useMachinePrefs()
    expect(p.collapsed.value).toEqual([])
    expect(localStorage.getItem(MACHINES_KEY)).toBeNull()

    p.toggle('a')
    expect(localStorage.getItem(MACHINES_KEY)).toBe('["a"]')
    expect(useMachinePrefs().collapsed.value).toEqual(['a'])
    p.toggle('local')
    p.toggle('a')
    expect(localStorage.getItem(MACHINES_KEY)).toBe('["local"]')
    p.toggle('local')
    expect(localStorage.getItem(MACHINES_KEY)).toBe('[]')
    expect(useMachinePrefs().collapsed.value).toEqual([])
  })

  it('expand, keepOnly and bad data', () => {
    localStorage.setItem(MACHINES_KEY, '["a","b",3,null]')
    const setItem = vi.spyOn(Storage.prototype, 'setItem')
    const p = useMachinePrefs()
    expect(p.collapsed.value).toEqual(['a', 'b'])
    p.expand('x')
    p.keepOnly(new Set(['a', 'b', 'c']))
    expect(setItem).not.toHaveBeenCalled()
    p.expand('a')
    expect(p.collapsed.value).toEqual(['b'])
    p.keepOnly(new Set(['local']))
    expect(p.collapsed.value).toEqual([])
    expect(localStorage.getItem(MACHINES_KEY)).toBe('[]')

    for (const saved of ['not json', '{"a":1}', '"a"', 'null']) {
      localStorage.setItem(MACHINES_KEY, saved)
      expect(useMachinePrefs().collapsed.value).toEqual([])
    }
  })
})
