import { effectScope, type EffectScope, onScopeDispose, watch } from 'vue'
import { draftsRead, draftsSettled } from '../files/edit/drafts'
import { mayHaveWords } from '../files/edit/handoff'
import { openFolderLink } from '../files/extraPanes'
import { lockState } from '../lock'
import { session } from '../session'
import { packTab } from '../workspace/pack'
import { asTab, partsIn } from '../workspace/parts'
import {
  insertTab,
  isSame,
  openFile,
  openSession,
  openTerminal,
  setElsewhere,
  setSkipInHistory,
  type Tab,
  tabKey,
  tabs,
} from '../workspace/tabs'
import { holdClose } from './life'
import { me, settled } from './me'
import { isOpen, type Message, onMessage, post } from './messages'
import { askFor, isMoving, listening } from './move'
import { bringToFront } from './open'
import { isDue } from './restore'
import {
  groupRecords,
  onRecords,
  readRecord,
  signedOut,
  whereIs,
  type WindowRecord,
} from './records'

const TWICE_MS = 1000

const tabsIn = ({ layout }: WindowRecord): Tab[] => partsIn(layout.root).flatMap((p) => p.tabs)

function goTo(tab: Tab, line?: number): void {
  if (tab.kind === 'session') openSession(tab.machine, tab.id)
  else if (tab.kind === 'terminal') openTerminal(tab.machine, tab.id)
  else openFile(tab.machine, tab.path, line)
}

async function bringHere(id: string, tab: Tab, line?: number): Promise<boolean> {
  await listening
  const record = readRecord(id)
  const there = record && tabsIn(record).find((t) => isSame(t, tab))
  if (!there || !(await isOpen(id))) return false
  if (!(await askFor({ from: id, key: tabKey(there) }))) return false
  if (line !== undefined) goTo(tab, line)
  return true
}

export async function goToTab(tab: Tab, line?: number): Promise<boolean> {
  if (whereIs(tabKey(tab)) === null) return false
  await settled
  const id = whereIs(tabKey(tab))
  if (id === null) return false
  if (isDue(id) && !(await isOpen(id))) return false
  if (await bringToFront(id)) {
    post('show', { to: id, tab, line })
    return true
  }
  return bringHere(id, tab, line)
}

function onShow({ tab: sent, line }: Message): void {
  const tab = asTab(sent)
  if (tab === null || signedOut()) return
  if (line !== undefined && (!Number.isInteger(line) || (line as number) < 1)) return
  const at = line as number | undefined
  if (tabs.value.some((t) => isSame(t, tab))) goTo(tab, at)
  else insertTab(tab.kind === 'file' && at !== undefined ? { ...tab, line: at } : tab, null)
}

function onFolder({ machine, path }: Message): void {
  if (!me.value?.main || signedOut()) return
  if (typeof machine === 'string' && typeof path === 'string') openFolderLink(machine, path)
}

const othersWith = (tab: Tab): [string, WindowRecord][] =>
  [...groupRecords()].filter(
    ([id, r]) => id !== me.value?.id && !r.waiting && tabsIn(r).some((t) => isSame(t, tab)),
  )

function keepersOf(tab: Tab): string[] {
  const mine = me.value
  if (mine === null || mine.main) return []
  return othersWith(tab)
    .map(([id]) => id)
    .filter((id) => id === 'main' || id < mine.id)
}

async function giveUp(key: string): Promise<void> {
  await draftsRead()
  const tab = tabs.value.find((t) => tabKey(t) === key)
  if (!tab) return
  const answers = await Promise.all(keepersOf(tab).map((id) => isOpen(id)))
  const isBusy = !session.signedIn || lockState.locked || isMoving(key)
  if (!answers.includes(true) || isBusy) return
  if (tab.kind === 'file' && mayHaveWords(tab.machine, tab.path)) return
  const free = holdClose()
  const packed = await packTab(key)
  if (keepersOf(tab).length > 0) packed?.forget()
  else packed?.keep()
  await draftsSettled()
  free()
}

function followTwice(): void {
  let timer: ReturnType<typeof setTimeout> | undefined
  let ended = false
  const twice = () => tabs.value.filter((t) => keepersOf(t).length > 0).map(tabKey)
  const look = () => {
    if (ended || timer !== undefined) return
    const before = twice()
    if (before.length === 0) return
    timer = setTimeout(async () => {
      for (const key of twice()) if (before.includes(key)) await giveUp(key)
      timer = undefined
      look()
    }, TWICE_MS)
  }
  const stopHearing = onRecords(look)
  // A `storage` event tells of this window's own writes only the others.
  watch(tabs, look, { immediate: true })
  onScopeDispose(() => {
    ended = true
    stopHearing()
    clearTimeout(timer)
  })
}

let scope: EffectScope | null = null

export async function startFind(): Promise<void> {
  if (me.value === null || scope) return
  scope = effectScope(true)
  setElsewhere((tab, line, how) => {
    if (how === 'click') return goToTab(tab, line)
    const id = whereIs(tabKey(tab))
    return id === null ? Promise.resolve(false) : bringHere(id, tab, line)
  })
  setSkipInHistory((tab) => othersWith(tab).some(([, { left }]) => left === undefined))
  await settled
  scope?.run(() => {
    onScopeDispose(onMessage('show', onShow))
    onScopeDispose(onMessage('folder', onFolder))
    followTwice()
  })
}

export function stopFind(): void {
  scope?.stop()
  scope = null
  setElsewhere(null)
  setSkipInHistory(null)
}
