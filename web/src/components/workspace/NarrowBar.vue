<script setup lang="ts">
import { computed, useTemplateRef, watch } from 'vue'
import { baseName } from '../../files/path'
import { isShown, sessionsOf, statusOf, titleOf } from '../../sessions'
import { terminalNames, terminalOf } from '../../terminals'
import { texts } from '../../texts'
import { touchPrimary } from '../../touch'
import { setDrawer, setRightDrawer } from '../../ui'
import { useRename } from '../../useRename'
import { narrowScreen } from '../../workspace/layout'
import { sidePanelCount, sidePanelName } from '../../workspace/rightView'
import { activeTab, fullPathOf, isListed, tabKey, tabLabel, tabs } from '../../workspace/tabs'
import Icon from '../ui/Icon.vue'
import TerminalOptions from '../terminal/TerminalOptions.vue'
import RenameField from '../ui/RenameField.vue'
import StatusMark from '../ui/StatusMark.vue'
import CountBadge from './CountBadge.vue'
import GroupIcon from './GroupIcon.vue'
import TabList from './TabList.vue'

const sessionTab = computed(() => (activeTab.value?.kind === 'session' ? activeTab.value : null))
const fileTab = computed(() =>
  activeTab.value === null || isListed(activeTab.value) ? null : activeTab.value,
)
const terminalTab = computed(() => (activeTab.value?.kind === 'terminal' ? activeTab.value : null))
const diffTab = computed(() => (activeTab.value?.kind === 'diff' ? activeTab.value : null))
const current = computed(() => {
  const t = sessionTab.value
  return t === null ? null : (sessionsOf(t.machine).sessions?.find((s) => s.id === t.id) ?? null)
})
const status = computed(() => {
  const t = sessionTab.value
  if (t === null || current.value === null) return null
  return statusOf(current.value, isShown(t.machine, t.id))
})

const onTouch = touchPrimary()
const listedTab = computed(() => sessionTab.value ?? terminalTab.value)
const terminal = computed(() => {
  const t = terminalTab.value
  return t === null ? null : terminalOf(t.machine, t.id)
})
const named = computed(() => {
  if (current.value) {
    const { title } = current.value
    return { name: title, shown: titleOf(current.value), placeholder: texts.untitledConversation }
  }
  if (terminal.value === null) return null
  const { name } = terminal.value
  return { name, shown: name, placeholder: texts.terminal }
})

const renameButton = useTemplateRef<HTMLButtonElement>('renameButton')
const rename = useRename(
  () => listedTab.value?.id ?? '',
  () => renameButton.value,
  () => listedTab.value?.machine ?? 'local',
  () => (terminalTab.value ? terminalNames : undefined),
)
const { editing: renaming, busy: renameBusy, error: renameError } = rename
watch(
  () => (activeTab.value ? tabKey(activeTab.value) : null),
  () => rename.reset(),
)

const btn =
  'inline-grid size-7 shrink-0 place-items-center rounded-md text-muted transition-colors duration-100 hover:bg-sunken hover:text-fg'
</script>

<template>
  <header
    v-show="narrowScreen"
    class="flex h-11 shrink-0 items-center gap-1.5 border-b border-line px-1.5"
    data-test="narrow-bar"
  >
    <button
      type="button"
      :class="btn"
      :aria-label="texts.openConversationList"
      :data-tip="texts.openConversationList"
      data-test="open-list"
      @click="setDrawer(true)"
    >
      <Icon name="menu" />
    </button>
    <template v-if="named">
      <StatusMark v-if="status" :status="status" />
      <Icon v-else-if="terminalTab" name="terminal" :size="14" class="shrink-0 text-muted" />
      <h1 class="min-w-0 flex-1 truncate text-[13.5px] font-medium text-fg" data-test="narrow-title">
        <RenameField
          v-if="renaming"
          class="h-7 w-full rounded-md border border-line-strong bg-surface px-1.5 text-fg focus:border-accent focus:outline-none"
          :value="named.name"
          :placeholder="named.placeholder"
          :busy="renameBusy"
          @save="rename.save"
          @cancel="rename.cancel"
        />
        <button
          v-else
          ref="renameButton"
          type="button"
          class="max-w-full truncate rounded text-left"
          :data-tip="texts.rename"
          data-test="narrow-rename"
          @click="rename.start"
        >
          {{ named.shown }}
        </button>
      </h1>
    </template>
    <template v-else-if="terminalTab">
      <Icon name="terminal" :size="14" class="shrink-0 text-muted" />
      <h1 class="min-w-0 flex-1 truncate text-[13.5px] font-medium text-fg" data-test="narrow-title">
        {{ tabLabel(terminalTab).title }}
      </h1>
    </template>
    <template v-else-if="fileTab">
      <GroupIcon v-if="diffTab" :group="diffTab.group" />
      <h1
        class="min-w-0 flex-1 truncate text-[13.5px] font-medium text-fg"
        :data-tip="diffTab ? fullPathOf(diffTab) : undefined"
        data-test="narrow-title"
      >
        {{ baseName(fileTab.machine, fileTab.path) }}
      </h1>
    </template>
    <span v-else class="flex-1" />
    <TerminalOptions
      v-if="onTouch && narrowScreen && terminalTab && terminal"
      :key="tabKey(terminalTab)"
      :machine="terminalTab.machine"
      :id="terminalTab.id"
      @rename="rename.start"
    />
    <TabList v-if="tabs.length > 0" variant="count" :tabs="tabs" :active="activeTab" />
    <button
      type="button"
      class="relative"
      :class="btn"
      :aria-label="sidePanelName"
      :data-tip="sidePanelName"
      data-test="narrow-files"
      @click="setRightDrawer(true)"
    >
      <Icon name="rightPanel" />
      <CountBadge :count="sidePanelCount" />
    </button>
  </header>
  <p
    v-if="renameError"
    v-show="narrowScreen"
    class="shrink-0 border-b border-line px-3 py-1.5 text-[12px] text-error"
    role="alert"
    data-test="narrow-rename-error"
  >
    {{ renameError }}
  </p>
</template>
