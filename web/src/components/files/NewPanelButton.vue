<script setup lang="ts">
// New panel (PRD-43): adds a file list and puts the focus on its machine. On the main list's top on
// a wide screen, beside the tabs on a narrow one.
import { computed } from 'vue'
import { addPane, focusDrawn, paneElement } from '../../files/extraPanes'
import { panes } from '../../files/panes'
import { texts } from '../../texts'
import Icon from '../ui/Icon.vue'
import { iconButton } from './iconButton'

const waiting = computed(() => panes.main.location === null)

function addList() {
  if (waiting.value) return
  const id = addPane()
  void focusDrawn(
    () => paneElement(id)?.querySelector<HTMLElement>('[data-test=panel-machine] button') ?? null,
  )
}
</script>

<template>
  <!-- `aria-disabled`, not `disabled`: a button disabled while it has the focus would lose it. -->
  <button
    type="button"
    :class="iconButton()"
    :aria-disabled="waiting || undefined"
    :aria-label="texts.newPanel"
    :data-tip="texts.newPanel"
    data-test="panel-new"
    @click="addList"
  >
    <Icon name="panelPlus" />
  </button>
</template>
