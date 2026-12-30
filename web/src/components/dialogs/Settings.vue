<script setup lang="ts">
// Settings (PRD-62): one dialog with its parts listed on the left, or above them on a narrow screen.
// The part shown is `ui.section`. The others are unmounted, and read again when shown, but for
// Machines: once shown it stays, only hidden, until the dialog is closed, as unmounting it cancels
// a machine being added. Plugins and Services draw their own heading, with more beside it. So does
// System prompt, which has the whole pane to itself: only its text scrolls. Enlarged, it is the only
// thing in the dialog; above a phone's keyboard the list of parts makes room for it. Services is only listed when there are some, so they are read whichever
// part is shown.
import { computed, onBeforeUnmount, ref, useTemplateRef, watch } from 'vue'
import { machineOf, machinesState } from '../../machines'
import { followServices, servicesState } from '../../services'
import { texts } from '../../texts'
import { type SettingsSection, ui } from '../../ui'
import Icon from '../ui/Icon.vue'
import type { IconName } from '../ui/icons'
import Modal from '../ui/Modal.vue'
import Agents from './Agents.vue'
import Devices from './Devices.vue'
import Machines from './Machines.vue'
import Plugins from './Plugins.vue'
import Services from './Services.vue'
import SystemPrompt from './SystemPrompt.vue'
import ThisDevice from './ThisDevice.vue'
import Variables from './Variables.vue'

const emit = defineEmits<{ close: [] }>()

const SECTIONS: { id: SettingsSection; label: string; icon: IconName }[] = [
  { id: 'thisDevice', label: texts.thisDevice, icon: 'screen' },
  { id: 'agents', label: texts.agents, icon: 'terminal' },
  { id: 'systemPrompt', label: texts.systemPrompt, icon: 'file' },
  { id: 'plugins', label: texts.plugins, icon: 'plug' },
  { id: 'services', label: texts.services, icon: 'globe' },
  { id: 'variables', label: texts.variables, icon: 'list' },
  { id: 'machines', label: texts.machines, icon: 'server' },
  { id: 'devices', label: texts.devices, icon: 'devices' },
]
onBeforeUnmount(followServices())
const listed = computed(() =>
  SECTIONS.filter((s) => s.id !== 'services' || (servicesState.list ?? []).length > 0),
)
watch(
  () => ui.section === 'services' && servicesState.list?.length === 0,
  (isNothing) => {
    if (isNothing) ui.section = 'thisDevice'
  },
  { immediate: true },
)
const heading = computed(() => SECTIONS.find((s) => s.id === ui.section)?.label)

function show(section: SettingsSection, e: MouseEvent) {
  // Safari gives a button no focus when it is clicked.
  ;(e.currentTarget as HTMLElement).focus()
  ui.section = section
}

const promptEl = useTemplateRef<InstanceType<typeof SystemPrompt>>('prompt')
const isBig = ref(false)
watch(
  () => ui.section,
  () => (isBig.value = false),
)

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

// The machine picked in Agents, System prompt, Plugins, Services or Variables was removed. Here, as it
// can be while Machines is shown.
watch(
  () => machinesState.loaded && ui.machine !== 'local' && machineOf(ui.machine) === null,
  (isGone) => {
    if (isGone) ui.machine = 'local'
  },
  { immediate: true },
)
</script>

<template>
  <Modal
    :title="texts.settings"
    panes
    :bare="isBig"
    :on-escape="() => promptEl?.escape() ?? false"
    @close="emit('close')"
  >
    <nav
      v-show="!isBig"
      :aria-label="texts.settings"
      class="scroll-thin flex gap-1 border-line p-2 max-md:flex-wrap max-md:gap-x-0.5 max-md:border-b max-md:px-1 md:w-[180px] md:shrink-0 md:flex-col md:overflow-y-auto md:border-r"
      :class="ui.section === 'systemPrompt' ? 'max-md:overflow-y-auto' : 'max-md:shrink-0'"
    >
      <button
        v-for="{ id, label, icon } in listed"
        :key="id"
        type="button"
        class="inline-flex h-8 shrink-0 items-center gap-2 rounded-lg px-2.5 text-left text-[13px] hover:bg-sunken hover:text-fg max-md:gap-1 max-md:px-1"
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
      class="min-w-0 flex-1"
      :class="
        ui.section === 'systemPrompt'
          ? [
              'flex flex-col px-3.5 py-3 max-md:min-h-[270px] md:min-h-0 md:py-3.5',
              isBig ? 'md:px-[22px]' : 'md:px-4',
            ]
          : 'scroll-thin min-h-0 overflow-y-auto px-5 py-4'
      "
      data-test="settings-content"
    >
      <SystemPrompt v-if="ui.section === 'systemPrompt'" ref="prompt" v-model:big="isBig" />
      <h3
        v-else-if="ui.section !== 'plugins' && ui.section !== 'services'"
        class="mb-3 text-[15px] font-semibold"
        data-test="settings-heading"
      >
        {{ heading }}
      </h3>
      <ThisDevice v-if="ui.section === 'thisDevice'" />
      <Agents v-else-if="ui.section === 'agents'" />
      <Plugins v-else-if="ui.section === 'plugins'" />
      <Services v-else-if="ui.section === 'services'" />
      <Variables v-else-if="ui.section === 'variables'" />
      <Devices v-else-if="ui.section === 'devices'" @close="emit('close')" />
      <Machines v-if="machinesShown" v-show="ui.section === 'machines'" />
    </div>
  </Modal>
</template>
