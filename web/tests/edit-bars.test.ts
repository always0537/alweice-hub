// The bar above a file being edited (PRD-40): why what was typed is not saved, and its buttons.
import { describe, expect, it, vi } from 'vitest'
import { setKept } from '../src/files/edit/draftHooks'
import type { Notice } from '../src/files/edit/edits'
import { arrive, fakeFile } from './edit-helpers'
import {
  button,
  has,
  heard,
  inEditor,
  machine,
  open,
  PATH,
  pause,
  press,
  rowsOf,
  type,
  type View,
  viewOf,
  useEditViews,
} from './edit-view-helpers'

useEditViews()

const CHANGED = 'This file was changed while you were editing.'
const DELETED = 'This file was deleted or moved while you were editing.'
const CANNOT_KEEP = "Not saved. This browser can't keep your text, so don't close this page."
const OFFLINE =
  'box is offline. Your text is kept in this browser and will be saved when it is back.'
const barsIn = (w: View) => w.findAll('[data-test=edit-bar]')
const bar = (w: View) => w.get('[data-test=edit-bar]')

/** Something typed, then others write `theirs`. */
async function conflict(theirs = 'theirs') {
  const file = fakeFile(PATH, 'one')
  const opened = await open()
  await type(opened.w, ' mine')
  file.set(theirs)
  await heard()
  return { file, ...opened }
}
async function deleted() {
  const file = fakeFile(PATH, 'one')
  const opened = await open()
  await type(opened.w, ' mine')
  file.remove()
  await heard()
  return { file, ...opened }
}

describe('what it says', () => {
  const changed = [CHANGED, 'Compare', 'Keep mine', 'Use theirs']
  const gone = [DELETED, 'Save it again', 'Discard']
  const diskFull = 'Could not save: disk is full'
  const cases: [string, Notice, string[][]][] = [
    ['changed', { kind: 'changed' }, [changed]],
    ['deleted', { kind: 'deleted' }, [gone]],
    ['offline', { kind: 'offline' }, [[OFFLINE]]],
    [
      'no-hub',
      { kind: 'no-hub' },
      [["Can't reach Alweice Hub. Your text is kept in this browser and will be saved when it is back."]],
    ],
    [
      'incompatible',
      { kind: 'incompatible' },
      [["This machine's Alweice Hub version doesn't match this one. Your text is kept in this browser."]],
    ],
    [
      'unencodable',
      { kind: 'unencodable', detail: '😀' },
      [['Big5 can\'t store "😀".', 'Convert to UTF-8']],
    ],
    ['in use', { kind: 'failed', detail: 'IN_USE' }, [['Could not save: in use by another program', 'Try again']]],
    ['denied', { kind: 'failed', detail: 'PERMISSION_DENIED' }, [['Could not save: permission denied', 'Try again']]],
    ['disk full', { kind: 'failed', detail: 'DISK_FULL' }, [[diskFull, 'Try again']]],
    ['another failure', { kind: 'failed', detail: 'FAILED' }, [['Could not save: something went wrong', 'Try again']]],
    ['not kept, changed', { kind: 'cannot-keep', next: { kind: 'changed' } }, [[CANNOT_KEEP], changed]],
    [
      'not kept, failed',
      { kind: 'cannot-keep', next: { kind: 'failed', detail: 'DISK_FULL' } },
      [[CANNOT_KEEP], [diskFull, 'Try again']],
    ],
    [
      'deleted, failed',
      { kind: 'deleted', next: { kind: 'failed', detail: 'DISK_FULL' } },
      [gone, [diskFull]],
    ],
    [
      'changed, unencodable',
      { kind: 'changed', next: { kind: 'unencodable', detail: '😀' } },
      [changed, ['Big5 can\'t store "😀".']],
    ],
    [
      'not kept, deleted, failed',
      { kind: 'cannot-keep', next: { kind: 'deleted', next: { kind: 'failed', detail: 'DISK_FULL' } } },
      [[CANNOT_KEEP], gone, [diskFull]],
    ],
  ]

  it.each(cases)('%s: its words and just its buttons (V1, V2)', async (_, notice, rows) => {
    await machine()
    fakeFile(PATH, 'one', { encoding: 'big5' }, 'm1')
    const { w, doc } = await open('m1')
    expect(has(w, 'edit-bar')).toBe(false)
    doc.notice = notice
    await arrive()
    expect(rowsOf(w)).toEqual(rows)
    expect(bar(w).attributes('data-kind')).toBe(notice.kind)
    const kinds = []
    for (let n = notice.next; n; n = n.next) kinds.push(n.kind)
    const next = w.findAll('[data-test=edit-bar-next]')
    expect(next.map((x) => x.attributes('data-next'))).toEqual(kinds)
  })

  it('names this computer (V1)', async () => {
    fakeFile(PATH, 'one')
    const { w, doc } = await open()
    doc.notice = { kind: 'offline' }
    await arrive()
    expect(rowsOf(w)).toEqual([[OFFLINE.replace('box', 'This computer')]])
  })

  it.each([
    ['changed', 'alert'],
    ['deleted', 'alert'],
    ['unencodable', 'alert'],
    ['failed', 'alert'],
    ['cannot-keep', 'alert'],
    ['offline', 'status'],
    ['no-hub', 'status'],
    ['incompatible', 'status'],
  ] as const)('%s is an %s for a screen reader, and takes no focus (V7)', async (kind, role) => {
    fakeFile(PATH, 'one')
    const { w, doc } = await open()
    viewOf(w).focus()
    doc.notice = kind === 'cannot-keep' ? { kind, next: { kind: 'offline' } } : { kind }
    await arrive()
    expect(bar(w).attributes('role')).toBe(role)
    expect(inEditor(w)).toBe(true)
  })
})

describe('one bar at a time (V3)', () => {
  it('offline goes before changed, which shows once the machine is back', async () => {
    await machine()
    const file = fakeFile(PATH, 'one', {}, 'm1')
    const { w } = await open('m1')
    await type(w, ' mine')
    file.set('theirs')
    await pause()
    expect(rowsOf(w)[0]![0]).toBe(CHANGED)
    await machine({ state: 'offline' })
    expect(barsIn(w)).toHaveLength(1)
    expect(rowsOf(w)).toEqual([[OFFLINE]])
    const { element } = bar(w)
    await machine()
    expect(barsIn(w)).toHaveLength(1)
    expect(rowsOf(w)[0]![0]).toBe(CHANGED)
    // A new element: an alert is only told of when it appears.
    expect(bar(w).element).not.toBe(element)
  })

  it('with words the browser cannot keep, what else is wrong is in the same bar', async () => {
    await machine()
    fakeFile(PATH, 'one', {}, 'm1')
    const { w } = await open('m1')
    await type(w, ' mine')
    setKept('m1', PATH, false)
    await arrive()
    expect(has(w, 'edit-bar')).toBe(false)
    await machine({ state: 'offline' })
    expect(barsIn(w)).toHaveLength(1)
    expect(rowsOf(w)).toEqual([[CANNOT_KEEP], [OFFLINE]])
  })
})

describe('its buttons', () => {
  it('Try again saves (V4)', async () => {
    const file = fakeFile(PATH, 'one')
    const { w } = await open()
    file.failSaves('IN_USE', 409)
    await type(w, ' mine')
    await pause()
    expect(rowsOf(w)).toEqual([['Could not save: in use by another program', 'Try again']])
    file.failSaves(null)
    await press(w, 'edit-try-again')
    expect(file.text).toBe('one mine')
    expect(has(w, 'edit-bar')).toBe(false)
  })

  it('Save it again makes the file, and says why it could not (V1, V4)', async () => {
    const { file, w } = await deleted()
    file.failSaves('DISK_FULL', 507)
    await press(w, 'edit-save-again')
    expect(rowsOf(w)).toEqual([
      [DELETED, 'Save it again', 'Discard'],
      ['Could not save: disk is full'],
    ])
    file.failSaves(null)
    await press(w, 'edit-save-again')
    expect(file.there).toBe(true)
    expect(file.text).toBe('one mine')
    expect(has(w, 'edit-bar')).toBe(false)
  })

  it('Discard forgets what was typed (V4)', async () => {
    const { file, w, doc } = await deleted()
    await press(w, 'edit-discard')
    expect(doc.text()).toBe('one')
    expect(file.there).toBe(false)
    expect(has(w, 'edit-bar')).toBe(false)
  })

  it('Convert to UTF-8 saves the file so (V4)', async () => {
    const file = fakeFile(PATH, 'one', { encoding: 'big5' })
    const { w } = await open()
    await type(w, '😀')
    await pause()
    expect(rowsOf(w)).toEqual([['Big5 can\'t store "😀".', 'Convert to UTF-8']])
    await press(w, 'edit-convert')
    expect(file).toMatchObject({ text: 'one😀', encoding: 'utf-8' })
    expect(has(w, 'edit-bar')).toBe(false)
  })

  it('Keep mine writes over what the disk had when it was pressed (V5)', async () => {
    const { file, w, doc } = await conflict()
    file.set('theirs again')
    await heard()
    const { hash } = file
    const keep = vi.spyOn(doc, 'keepMine')
    await press(w, 'edit-keep-mine')
    expect(keep).toHaveBeenCalledExactlyOnceWith(hash)
    expect(file.saves).toHaveLength(1)
    expect(file.text).toBe('one mine')
    expect(has(w, 'edit-bar')).toBe(false)
  })

  it('Keep mine leaves alone what nobody was told of yet (V5)', async () => {
    const { file, w } = await conflict()
    file.set('unseen')
    await press(w, 'edit-keep-mine')
    expect(file.text).toBe('unseen')
    expect(rowsOf(w)).toEqual([[CHANGED, 'Compare', 'Keep mine', 'Use theirs']])
    await press(w, 'edit-keep-mine')
    expect(file.text).toBe('one mine')
  })

  it('Use theirs shows what the disk has (V6)', async () => {
    const { file, w } = await conflict()
    await press(w, 'edit-use-theirs')
    expect(viewOf(w).state.doc.toString()).toBe('theirs')
    expect(file.saves).toHaveLength(0)
    expect(has(w, 'edit-bar')).toBe(false)
  })

  it.each([
    ['edit-keep-mine', conflict, 'one mine'],
    ['edit-use-theirs', conflict, 'theirs'],
    ['edit-save-again', deleted, 'one mine'],
  ])('%s works under words the browser cannot keep (V1)', async (name, make, text) => {
    const { file, w, doc } = await make()
    setKept('local', PATH, false)
    await arrive()
    expect(rowsOf(w)[0]).toEqual([CANNOT_KEEP])
    await press(w, name)
    expect(file.text).toBe(text)
    expect(doc.text()).toBe(text)
    expect(has(w, 'edit-bar')).toBe(false)
  })

  it('are disabled until what was pressed is done, whatever is told meanwhile (V4)', async () => {
    const { file, w, doc } = await conflict()
    const release = file.holdSaves()
    await press(w, 'edit-keep-mine')
    expect(button(w, 'edit-keep-mine').disabled).toBe(true)
    expect(button(w, 'edit-use-theirs').disabled).toBe(true)
    button(w, 'edit-keep-mine').click()
    doc.notice = { kind: 'failed', detail: 'FAILED' }
    await arrive()
    expect(button(w, 'edit-try-again').disabled).toBe(true)
    release()
    await arrive()
    expect(file.saves).toHaveLength(1)
    expect(file.text).toBe('one mine')
  })

  it('give the focus to the editor when they go', async () => {
    const { w } = await conflict()
    await press(w, 'edit-keep-mine')
    expect(inEditor(w)).toBe(true)
  })

  it('leave the focus where the user put it meanwhile', async () => {
    const { file, w } = await conflict()
    const other = document.body.appendChild(document.createElement('input'))
    const release = file.holdSaves()
    await press(w, 'edit-keep-mine')
    other.focus()
    release()
    await arrive()
    expect(has(w, 'edit-bar')).toBe(false)
    expect(document.activeElement).toBe(other)
  })
})
