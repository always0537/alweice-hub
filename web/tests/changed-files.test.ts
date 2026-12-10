// The diff view the tool card draws a file edit with.
import { afterEach, describe, expect, it } from 'vitest'
import { mount, type VueWrapper } from '@vue/test-utils'
import type { ToolDiff } from '../src/api'
import DiffView from '../src/components/conversation/DiffView.vue'
import { useFakeCore } from './harness'

useFakeCore()

const mounted: VueWrapper[] = []
function track<T extends VueWrapper>(w: T): T {
  mounted.push(w)
  return w
}

afterEach(() => {
  for (const w of mounted.splice(0)) w.unmount()
})

const diffView = (diff: ToolDiff) => track(mount(DiffView, { props: { diff } }))

/** Each row's kind and text. */
const rowsOf = (w: { findAll: VueWrapper['findAll'] }) =>
  w.findAll('[data-row]').map((r) => [r.attributes('data-row'), r.text()])

describe('the diff view', () => {
  it('diff view draws rows', () => {
    let w = diffView({ path: 'a', oldText: 'old\n', newText: 'new\n' })
    expect(rowsOf(w)).toEqual([
      ['del', '−old'],
      ['add', '+new'],
    ])
    const rows = w.findAll('[data-row]')
    expect(rows[0]!.classes()).toEqual(expect.arrayContaining(['bg-del', 'text-del-ink']))
    expect(rows[1]!.classes()).toEqual(expect.arrayContaining(['bg-add', 'text-add-ink']))
    // Kept lines have a blank sign.
    w = diffView({ path: 'a', oldText: 'x\nold\n', newText: 'x\nnew\n' })
    expect(w.findAll('[data-row]').map((r) => r.attributes('data-row'))).toEqual(['ctx', 'del', 'add'])
    // A new file: all added.
    w = diffView({ path: 'n', oldText: null, newText: 'a\nb\n' })
    expect(rowsOf(w)).toEqual([
      ['add', '+a'],
      ['add', '+b'],
    ])
    // Terminal color codes are taken out; nothing is read as HTML.
    w = diffView({ path: 'h', oldText: null, newText: '\x1b[31m<b>red</b>\x1b[0m\n' })
    expect(rowsOf(w)).toEqual([['add', '+<b>red</b>']])
    expect(w.find('b').exists()).toBe(false)
  })
})
