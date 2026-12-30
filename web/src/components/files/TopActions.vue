<script setup lang="ts">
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
import { iconButton } from './iconButton'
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

const rootRead = computed(() => {
  const r = root.value
  return r !== null && folderOf(machine, r)?.status === 'ready'
})

const shown = computed(() => {
  const r = root.value
  return registeredTopActions().filter(
    (a) => !a.when || (r !== null && a.when({ machine, root: r, pane: pane.id })),
  )
})

const buttons = useTemplateRef<HTMLElement>('buttons')

function treeFocus(): HTMLElement | null {
  const tree = paneElement(pane.id)?.querySelector<HTMLElement>('[data-test=tree]')
  return (
    tree?.querySelector<HTMLElement>('[data-test=tree-item][tabindex="0"]:not(:disabled)') ??
    tree ??
    null
  )
}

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

const iconOf = (a: TopAction) => (a.icon in iconPaths ? (a.icon as IconName) : null)

const tip = (a: TopAction) => (a.mutates && manage.value === 'outdated' ? outdated.value : a.label())

function run(a: TopAction) {
  const r = root.value
  if (r === null || disabled(a)) return
  closeTransfers()
  a.run({ machine, root: r, pane: pane.id })
}
</script>

<template>
  <div v-if="shown.length > 0" ref="buttons" class="flex shrink-0 items-center gap-0.5">
    <div v-for="a in shown" :key="a.id" class="flex items-center">
      <button
        type="button"
        :class="iconButton()"
        :disabled="disabled(a)"
        :aria-label="a.label()"
        :data-tip="tip(a)"
        :data-action="a.id"
        data-test="panel-action"
        @click="run(a)"
      >
        <Icon v-if="iconOf(a)" :name="iconOf(a)!" />
      </button>
      <TopActionMore
        v-if="(a.more?.() ?? []).length > 0 && root !== null"
        :action="a"
        :machine="machine"
        :root="root"
        :tip="tip(a)"
        :disabled="disabled(a)"
      />
    </div>
  </div>
</template>
