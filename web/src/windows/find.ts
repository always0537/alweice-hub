// One conversation or file is open in one place of a group of windows (PRD-42 decision 3): asked
// for in another one, its window comes to the front and shows it. That takes a click, so a tab an
// address asks for is brought here instead, with what is unsaved of it: opened here first, it would
// be without that. Where a tab is says the record of its window (ADR-42-3), which may be out of
// date. A folder is always shown by the main window, the only one with file lists (decision 4).
import { effectScope, type EffectScope, onScopeDispose } from 'vue'
import { openFolderLink } from '../files/extraPanes'
import { asTab, partsIn } from '../workspace/parts'
import {
  insertTab,
  openFile,
  openSession,
  setElsewhere,
  setSkipInHistory,
  type Tab,
  tabKey,
  tabs,
} from '../workspace/tabs'
import { me, settled } from './me'
import { isOpen, type Message, onMessage, post } from './messages'
import { askFor, listening } from './move'
import { bringToFront } from './open'
import { readRecord, sameKey, signedOut, whereIs, type WindowRecord } from './records'

const isSame = (a: Tab, b: Tab) => sameKey(tabKey(a)) === sameKey(tabKey(b))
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
  const id = whereIs(tabKey(tab))
  if (id === null) return false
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
  // Nobody can be asked meanwhile: a window that crashed is taken for one that is there.
  setSkipInHistory((tab) => whereIs(tabKey(tab)) !== null)
  // Until then this may be a copy of the window a message is for.
  await settled
  scope?.run(() => {
    onScopeDispose(onMessage('show', onShow))
    onScopeDispose(onMessage('folder', onFolder))
  })
}

/** As a page that is closed (tests). */
export function stopFind(): void {
  scope?.stop()
  scope = null
  setElsewhere(null)
  setSkipInHistory(null)
}
