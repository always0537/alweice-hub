<script setup lang="ts">
import { computed, useTemplateRef, watch } from 'vue'
import { baseName } from '../../files/path'
import { isShown, sessionsOf, statusOf, titleOf } from '../../sessions'
import { texts } from '../../texts'
import { setDrawer, setRightDrawer } from '../../ui'
import { useRename } from '../../useRename'
import { narrowScreen } from '../../workspace/layout'
import { activeTab, tabKey, tabLabel, tabs } from '../../workspace/tabs'
import Icon from '../ui/Icon.vue'
import RenameField from '../ui/RenameField.vue'
import StatusMark from '../ui/StatusMark.vue'
import TabList from './TabList.vue'

const sessionTab = computed(() => (activeTab.value?.kind === 'session' ? activeTab.value : null))
const fileTab = computed(() => (activeTab.value?.kind === 'file' ? activeTab.value : null))
const terminalTab = computed(() => (activeTab.value?.kind === 'terminal' ? activeTab.value : null))
const current = computed(() => {
  const t = sessionTab.value
  return t === null ? null : (sessionsOf(t.machine).sessions?.find((s) => s.id === t.id) ?? null)
})
const status = computed(() => {
  const t = sessionTab.value
  if (t === null || current.value === null) return null
  return statusOf(current.value, isShown(t.machine, t.id))
})

const renameButton = useTemplateRef<HTMLButtonElement>('renameButton')
const rename = useRename(
  () => sessionTab.value?.id ?? '',
  () => renameButton.value,
  () => sessionTab.value?.machine ?? 'local',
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
    <template v-if="current">
      <StatusMark v-if="status" :status="status" />
      <h1 class="min-w-0 flex-1 truncate text-[13.5px] font-medium text-fg" data-test="narrow-title">
        <RenameField
          v-if="renaming"
          class="h-7 w-full rounded-md border border-line-strong bg-surface px-1.5 text-fg focus:border-accent focus:outline-none"
          :value="current.title"
          :placeholder="texts.untitledConversation"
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
          {{ titleOf(current) }}
        </button>
      </h1>
    </template>
    <h1
      v-else-if="fileTab"
      class="min-w-0 flex-1 truncate text-[13.5px] font-medium text-fg"
      data-test="narrow-title"
    >
      {{ baseName(fileTab.machine, fileTab.path) }}
    </h1>
    <template v-else-if="terminalTab">
      <Icon name="terminal" :size="14" class="shrink-0 text-muted" />
      <h1 class="min-w-0 flex-1 truncate text-[13.5px] font-medium text-fg" data-test="narrow-title">
        {{ tabLabel(terminalTab).title }}
      </h1>
    </template>
    <span v-else class="flex-1" />
    <TabList v-if="tabs.length > 0" variant="count" :tabs="tabs" :active="activeTab" />
    <button
      type="button"
      :class="btn"
      :aria-label="texts.files"
      :data-tip="texts.files"
      data-test="narrow-files"
      @click="setRightDrawer(true)"
    >
      <Icon name="files" />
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
