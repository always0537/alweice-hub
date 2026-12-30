<script setup lang="ts">
// The small arrow beside a top button of the files panel (PRD-38 decision 28): its other ways of
// doing the same, in a list that drops down from it.
import { useId, useTemplateRef } from 'vue'
import type { MachineId } from '../../api'
import { usePane } from '../../files/panes'
import { closeTransfers } from '../../files/transfersView'
import type { TopAction, TopContext } from '../../files/treeActions'
import { useAnchoredPopover } from '../ui/anchoredPopover'
import Icon from '../ui/Icon.vue'

const { action, machine, root } = defineProps<{
  action: TopAction
  machine: MachineId
  root: string
  tip: string
  disabled: boolean
}>()

const pane = usePane()
const panelId = `top-more-${useId()}`
const buttonEl = useTemplateRef<HTMLButtonElement>('button')
const panelEl = useTemplateRef<HTMLDivElement>('panel')

function placeFor(r: DOMRect): Record<string, string> {
  const width = Math.min(200, window.innerWidth - 16)
  const left = Math.max(8, Math.min(r.right - width, window.innerWidth - 8 - width))
  return { left: `${left}px`, top: `${r.bottom + 4}px`, width: `${width}px` }
}

const { open, place, show, hide, onEscape, onFocusOut } = useAnchoredPopover(
  buttonEl,
  panelEl,
  placeFor,
  () => panelEl.value?.querySelector<HTMLElement>('[role=menuitem]'),
)
const onKey = (e: KeyboardEvent) => void onEscape(e)

function pick(run: (ctx: TopContext) => void) {
  hide(true)
  // As the button beside it: the tree, where it shows, comes back from under the transfers list.
  closeTransfers()
  run({ machine, root, pane: pane.id })
}
</script>

<template>
  <button
    ref="button"
    type="button"
    class="-ml-px inline-grid h-7 w-4 shrink-0 place-items-center rounded-md text-muted enabled:hover:bg-sunken enabled:hover:text-fg disabled:opacity-40"
    :disabled="disabled"
    :aria-label="action.label()"
    :data-tip="tip"
    aria-haspopup="menu"
    :aria-expanded="open"
    :aria-controls="panelId"
    :data-action="`${action.id}-more`"
    data-test="panel-action-more"
    @click="open ? hide(true) : show()"
    @keydown="onKey"
  >
    <Icon name="chevron" :size="10" class="rotate-90" />
  </button>
  <div
    :id="panelId"
    ref="panel"
    popover="manual"
    role="menu"
    tabindex="-1"
    :aria-label="action.label()"
    class="fixed inset-auto m-0 hidden flex-col rounded-lg border border-line bg-surface py-1 text-[13px] text-fg shadow-md outline-none open:flex"
    :style="place"
    data-test="panel-action-menu"
    @keydown="onKey"
    @focusout="onFocusOut"
  >
    <button
      v-for="item in action.more?.() ?? []"
      :key="item.id"
      type="button"
      role="menuitem"
      class="mx-1 rounded-md px-2 py-1.5 text-left hover:bg-surface-hover"
      :data-action="item.id"
      @click="pick(item.run)"
    >
      {{ item.label() }}
    </button>
  </div>
</template>
