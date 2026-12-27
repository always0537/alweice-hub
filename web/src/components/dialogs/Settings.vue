<script setup lang="ts">
// Settings (PRD-62): one dialog with its parts listed on the left, or above them on a narrow screen.
// The part shown is `ui.section`. The others are unmounted, and read again when shown, but for
// Machines: once shown it stays, only hidden, until the dialog is closed, as unmounting it cancels
// a machine being added. System prompt has the whole pane to itself: it draws its own heading, and only
// its text scrolls.
import { computed, ref, useTemplateRef, watch } from 'vue'
import { machineOf, machinesState } from '../../machines'
import { texts } from '../../texts'
import { type SettingsSection, ui } from '../../ui'
import Icon from '../ui/Icon.vue'
import type { IconName } from '../ui/icons'
import Modal from '../ui/Modal.vue'
import Agents from './Agents.vue'
import Devices from './Devices.vue'
import Machines from './Machines.vue'
import Plugins from './Plugins.vue'
import SystemPrompt from './SystemPrompt.vue'
import ThisDevice from './ThisDevice.vue'

const emit = defineEmits<{ close: [] }>()

const SECTIONS: { id: SettingsSection; label: string; icon: IconName }[] = [
  { id: 'thisDevice', label: texts.thisDevice, icon: 'screen' },
  { id: 'agents', label: texts.agents, icon: 'terminal' },
  { id: 'systemPrompt', label: texts.systemPrompt, icon: 'file' },
  { id: 'plugins', label: texts.plugins, icon: 'plug' },
  { id: 'machines', label: texts.machines, icon: 'server' },
  { id: 'devices', label: texts.devices, icon: 'devices' },
]
const heading = computed(() => SECTIONS.find((s) => s.id === ui.section)?.label)

function show(section: SettingsSection, e: MouseEvent) {
  // Safari gives a button no focus when it is clicked.
  ;(e.currentTarget as HTMLElement).focus()
  ui.section = section
}

const contentEl = useTemplateRef<HTMLElement>('content')
const machinesShown = ref(false)
watch(
  () => ui.section,
  (section) => {
    if (section === 'machines') machinesShown.value = true
  },
  { immediate: true },
)
watch(
  () => ui.section,
  () => {
    if (contentEl.value) contentEl.value.scrollTop = 0
  },
  { flush: 'post' },
)

// The machine picked in Agents, System prompt or Plugins was removed. Here, as it can be while Machines is shown.
watch(
  () => machinesState.loaded && ui.machine !== 'local' && machineOf(ui.machine) === null,
  (isGone) => {
    if (isGone) ui.machine = 'local'
  },
  { immediate: true },
)
</script>

<template>
  <Modal :title="texts.settings" panes @close="emit('close')">
    <nav
      :aria-label="texts.settings"
      class="scroll-thin flex shrink-0 gap-1 border-line p-2 max-md:flex-wrap max-md:border-b md:w-[180px] md:flex-col md:overflow-y-auto md:border-r"
    >
      <button
        v-for="{ id, label, icon } in SECTIONS"
        :key="id"
        type="button"
        class="inline-flex h-8 shrink-0 items-center gap-2 rounded-lg px-2.5 text-left text-[13px] hover:bg-sunken hover:text-fg"
        :class="ui.section === id ? 'bg-sunken font-medium text-fg' : 'text-muted'"
        :aria-current="ui.section === id ? 'page' : undefined"
        :data-test="`settings-nav-${id}`"
        @click="show(id, $event)"
      >
        <Icon :name="icon" />
        {{ label }}
      </button>
    </nav>
    <div
      ref="content"
      class="min-h-0 min-w-0 flex-1"
      :class="
        ui.section === 'systemPrompt'
          ? 'flex flex-col px-3.5 py-3 md:px-4 md:py-3.5'
          : 'scroll-thin overflow-y-auto px-5 py-4'
      "
      data-test="settings-content"
    >
      <SystemPrompt v-if="ui.section === 'systemPrompt'" />
      <h3 v-else class="mb-3 text-[15px] font-semibold" data-test="settings-heading">{{ heading }}</h3>
      <ThisDevice v-if="ui.section === 'thisDevice'" />
      <Agents v-else-if="ui.section === 'agents'" />
      <Plugins v-else-if="ui.section === 'plugins'" />
      <Devices v-else-if="ui.section === 'devices'" @close="emit('close')" />
      <Machines v-if="machinesShown" v-show="ui.section === 'machines'" />
    </div>
  </Modal>
</template>
