<script setup lang="ts">
// The buttons at the top of the files panel (PRD-38 I19): what the parts of PRD-38 register with
// `registerTopAction`, done on the panel's root. One that changes files cannot be pressed while
// the machine cannot change them or the root takes nothing; an older remote Hub says why in its
// tip. A button with more to offer has a small arrow beside it with those items.
import { computed, useTemplateRef, watch } from 'vue'
import type { MachineId } from '../../api'
import { focusDrawn, paneElement } from '../../files/extraPanes'
import { filesManage } from '../../files/manage'
import { usePane } from '../../files/panes'
import { closeTransfers } from '../../files/transfersView'
import { folderOf } from '../../files/tree'
import { contextOf, registeredTopActions, type TopAction } from '../../files/treeActions'
import { machineOf } from '../../machines'
import { texts } from '../../texts'
import Icon from '../ui/Icon.vue'
import { iconPaths, type IconName } from '../ui/icons'
import TopActionMore from './TopActionMore.vue'

const { machine } = defineProps<{ machine: MachineId }>()

const pane = usePane()
const root = computed(() => {
  const loc = pane.location
  return loc && loc.machine === machine ? loc.root : null
})
const manage = computed(() => filesManage(machine))
const outdated = computed(() => {
  const view = machineOf(machine)
  return texts.filesManageOutdated(view?.name ?? machine, view?.remoteVersion ?? texts.versionUnknown)
})

/** Whether the root is read: what it takes is known, and its path is the one the machine uses. */
const rootRead = computed(() => {
  const r = root.value
  return r !== null && folderOf(machine, r)?.status === 'ready'
})

/** The buttons to draw. One with a `when` waits for the root it is asked about. */
const shown = computed(() => {
  const r = root.value
  return registeredTopActions().filter(
    (a) => !a.when || (r !== null && a.when({ machine, root: r, pane: pane.id })),
  )
})

const buttons = useTemplateRef<HTMLElement>('buttons')

/** The row the keys are on in this list's tree; the tree itself when that row is not drawn. */
function treeFocus(): HTMLElement | null {
  const tree = paneElement(pane.id)?.querySelector<HTMLElement>('[data-test=tree]')
  return (
    tree?.querySelector<HTMLElement>('[data-test=tree-item][tabindex="0"]:not(:disabled)') ??
    tree ??
    null
  )
}

// A button that goes with the focus on it (Paste, what was cut now pasted) leaves it to the tree;
// a focus the user took elsewhere meanwhile stays there.
watch(shown, () => {
  const had = document.activeElement
  if (had === null || !buttons.value?.contains(had)) return
  void focusDrawn(() =>
    had.isConnected || document.activeElement !== document.body ? null : treeFocus(),
  )
})

function disabled(a: TopAction): boolean {
  const r = root.value
  if (r === null) return true
  if (!a.mutates) return false
  if (manage.value !== 'ok' || !rootRead.value) return true
  return !contextOf(machine, 'menu', pane.id).canPutInto({ path: r, root: true })
}

// `icon` is a name from icons.ts; a part naming one that is not there gets none drawn.
const iconOf = (a: TopAction) => (a.icon in iconPaths ? (a.icon as IconName) : null)

const tip = (a: TopAction) => (a.mutates && manage.value === 'outdated' ? outdated.value : a.label())

function run(a: TopAction) {
  const r = root.value
  if (r === null || disabled(a)) return
  // What it does shows in the tree (a name field, the root changed), which the transfers list
  // would keep hidden.
  closeTransfers()
  a.run({ machine, root: r, pane: pane.id })
}

const iconBtn =
  'inline-grid size-8 shrink-0 place-items-center rounded-lg border border-line text-muted enabled:hover:bg-sunken enabled:hover:text-fg disabled:opacity-40'
</script>

<template>
  <div v-if="shown.length > 0" ref="buttons" class="flex shrink-0 items-center gap-1.5">
    <div v-for="a in shown" :key="a.id" class="flex items-center">
      <button
        type="button"
        :class="iconBtn"
        :disabled="disabled(a)"
        :aria-label="a.label()"
        :data-tip="tip(a)"
        :data-action="a.id"
        data-test="panel-action"
        @click="run(a)"
      >
        <Icon v-if="iconOf(a)" :name="iconOf(a)!" :size="14" />
      </button>
      <TopActionMore
        v-if="(a.more?.() ?? []).length > 0 && root !== null"
        :action="a"
        :machine="machine"
        :root="root"
        :disabled="disabled(a)"
      />
    </div>
  </div>
</template>
