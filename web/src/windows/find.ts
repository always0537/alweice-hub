// One conversation or file is open in one place of a group of windows (PRD-42 decision 3): asked
// for in another one, its window comes to the front and shows it. That takes a click, so a tab an
// address asks for is brought here instead, with what is unsaved of it: opened here first, it would
// be without that. Where a tab is says the record of its window (ADR-42-3), which may be out of
// date. A folder is always shown by the main window, the only one with file lists (decision 4).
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

/** How long a tab may be in two windows: moving one, the two write their records at different times. */
const TWICE_MS = 1000

const tabsIn = ({ layout }: WindowRecord): Tab[] => partsIn(layout.root).flatMap((p) => p.tabs)

/** Goes to a tab this window has, at `line` when given. */
function goTo(tab: Tab, line?: number): void {
  if (tab.kind === 'session') openSession(tab.machine, tab.id)
  else openFile(tab.machine, tab.path, line)
}

/** Brings the tab here from window `id`, if that one is there and gives it. */
async function bringHere(id: string, tab: Tab, line?: number): Promise<boolean> {
  // Asked for before this window hears the others, the tab would be sent to nobody.
  await listening
  // That window knows it by the path as it is spelled there.
  const record = readRecord(id)
  const there = record && tabsIn(record).find((t) => isSame(t, tab))
  if (!there || !(await isOpen(id))) return false
  if (!(await askFor({ from: id, key: tabKey(there) }))) return false
  if (line !== undefined) goTo(tab, line)
  return true
}

/**
 * Goes to the tab in the other window of this group that has it. `true`: nothing is to open here,
 * as that was done, or the tab is here by now because its window cannot be brought to the front.
 * To be called in a click.
 */
export async function goToTab(tab: Tab, line?: number): Promise<boolean> {
  if (whereIs(tabKey(tab)) === null) return false
  // Before that it is not known which windows are still to be opened, nor whether this is a copy.
  await settled
  const id = whereIs(tabKey(tab))
  if (id === null) return false
  // Not found by its name, its record would go, and the other tabs in it. Opened here, this one is
  // taken out of the record before that window opens.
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

/** The records of the other windows of this group that have the tab, by the window's id. */
const othersWith = (tab: Tab): [string, WindowRecord][] =>
  [...groupRecords()].filter(
    ([id, r]) => id !== me.value?.id && !r.waiting && tabsIn(r).some((t) => isSame(t, tab)),
  )

/**
 * The windows that have the tab and keep it when this one has it too. All of them see the same
 * records, so one rule says who keeps it: the main window, else the one whose id comes first.
 */
function keepersOf(tab: Tab): string[] {
  const mine = me.value
  if (mine === null || mine.main) return []
  return othersWith(tab)
    .map(([id]) => id)
    .filter((id) => id === 'main' || id < mine.id)
}

/** Takes the tab out of this window, unless what is unsaved of it would go, or nobody keeps it. */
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
  // Closed there meanwhile, it stays here.
  if (keepersOf(tab).length > 0) packed?.forget()
  else packed?.keep()
  await draftsSettled()
  free()
}

/** Looks for tabs that stay in two windows, for as long as there are any. */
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
  // The browser tells of this window's own record only the others.
  watch(tabs, look, { immediate: true })
  onScopeDispose(() => {
    ended = true
    stopHearing()
    clearTimeout(timer)
  })
}

let scope: EffectScope | null = null

/** To be called before `startTabs`, which looks at the address of the page. */
export async function startFind(): Promise<void> {
  if (me.value === null || scope) return
  scope = effectScope(true)
  setElsewhere((tab, line, how) => {
    if (how === 'click') return goToTab(tab, line)
    const id = whereIs(tabKey(tab))
    return id === null ? Promise.resolve(false) : bringHere(id, tab, line)
  })
  // Nobody can be asked meanwhile. A window that was closed may have left its record, which says so;
  // that of one that crashed does not, and counts as there.
  setSkipInHistory((tab) => othersWith(tab).some(([, { left }]) => left === undefined))
  // Until then this may be a copy of the window a message is for.
  await settled
  scope?.run(() => {
    onScopeDispose(onMessage('show', onShow))
    onScopeDispose(onMessage('folder', onFolder))
    followTwice()
  })
}

/** As a page that is closed (tests). */
export function stopFind(): void {
  scope?.stop()
  scope = null
  setElsewhere(null)
  setSkipInHistory(null)
}
