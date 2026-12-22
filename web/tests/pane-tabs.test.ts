// The file lists on a narrow screen (PRD-43): one at a time, picked with the tabs on top.
import { describe, expect, it } from 'vitest'
import { paneNames } from '../src/files/paneNames'
import { MAIN } from '../src/files/panes'
import { machinesState } from '../src/machines'
import { useFakeCore } from './harness'
import { m1 } from './tree-helpers'

useFakeCore()

describe('the names (V1, V2)', () => {
  /** The names after the main list's, for lists at `places`: a path here, or `[machine, path]`. */
  function named(...places: (string | [string, string])[]) {
    const added = places.map((p, i) => {
      const [machine, root] = typeof p === 'string' ? ['local', p] : p
      return { id: `p${i + 1}`, location: { machine, root, expanded: [] } }
    })
    const main = { id: MAIN, location: { machine: 'local', root: '/w/reports', expanded: [] } }
    const [first, ...rest] = paneNames([main, ...added])
    expect(first).toBe('Main')
    return rest
  }
  function on(os: 'linux' | 'windows') {
    machinesState.localOs = os
    machinesState.list = [{ ...m1, name: 'office-pc' }]
  }

  it("are the folder's, with the folder above for two alike, and the other machine's name", () => {
    on('linux')
    expect(named('/w/reports')).toEqual(['reports'])
    expect(named('/w/project-a/src', '/w/project-b/src', '/w/docs')).toEqual([
      'project-a/src',
      'project-b/src',
      'docs',
    ])
    expect(named(['m1', '/r/reports'])).toEqual(['reports · office-pc'])
    expect(named('/w/reports', ['m1', '/w/reports'])).toEqual(['reports', 'reports · office-pc'])
    expect(named(['m1', '/a/src'], ['m1', '/b/src'])).toEqual([
      'a/src · office-pc',
      'b/src · office-pc',
    ])
    expect(named('/w/reports', '/w/reports')).toEqual(['reports', 'reports'])
    expect(named('/')).toEqual(['/'])
    on('windows')
    expect(named('D:\\')).toEqual(['D:\\'])
    expect(named('D:\\w\\reports', 'd:\\w\\reports\\')).toEqual(['reports', 'reports'])
  })

  it('go up until they differ, to the drive', () => {
    on('linux')
    expect(named('/x/a/src', '/y/a/src')).toEqual(['x/a/src', 'y/a/src'])
    expect(named('/a/src', '/x/a/src')).toEqual(['/a/src', 'x/a/src'])
    expect(named('/w/Main')).toEqual(['w/Main'])
    expect(named('/Main')).toEqual(['/Main'])
    expect(named(['m1', '/Main'])).toEqual(['Main · office-pc'])
    on('windows')
    expect(named('D:\\src', 'E:\\src')).toEqual(['D:/src', 'E:/src'])
  })
})
