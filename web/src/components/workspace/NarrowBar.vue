<script setup lang="ts">
// The bar above the main area on a narrow screen (PRD-37), in place of the tab bar: the button
// that opens the conversation list, then what the current tab is (a conversation's status mark
// and title, which renames it when pressed; a file's name), the number of tabs, which lists them,
// and Files. A rename's error shows under the bar.
import { computed, useTemplateRef, watch } from 'vue'
import { baseName } from '../../files/path'
import { openSession as openConversation, sessionsOf, statusOf, titleOf } from '../../sessions'
import { texts } from '../../texts'
import { setDrawer, setRightDrawer } from '../../ui'
import { useRename } from '../../useRename'
import { activeTab, tabKey, tabs } from '../../workspace/tabs'
import Icon from '../ui/Icon.vue'
import RenameField from '../ui/RenameField.vue'
import StatusMark from '../ui/StatusMark.vue'
import TabList from './TabList.vue'

const sessionTab = computed(() => (activeTab.value?.kind === 'session' ? activeTab.value : null))
const fileTab = computed(() => (activeTab.value?.kind === 'file' ? activeTab.value : null))
// The conversation of the current tab, once it is on its machine's list.
const current = computed(() => {
  const t = sessionTab.value
  return t === null ? null : (sessionsOf(t.machine).sessions?.find((s) => s.id === t.id) ?? null)
})
// Its status mark: a result counts as seen while it is the conversation open.
const status = computed(() => {
  const t = sessionTab.value
  if (t === null || current.value === null) return null
  const open = openConversation.value
  const isOpen = open !== null && open.machine === t.machine && open.id === t.id
  return statusOf(current.value, isOpen ? t.id : null)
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
    class="flex h-11 shrink-0 items-center gap-1.5 border-b border-line px-1.5 md:hidden"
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
    <span v-else class="flex-1" />
    <TabList v-if="tabs.length > 0" variant="count" />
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
    class="shrink-0 border-b border-line px-3 py-1.5 text-[12px] text-error md:hidden"
    role="alert"
    data-test="narrow-rename-error"
  >
    {{ renameError }}
  </p>
</template>
