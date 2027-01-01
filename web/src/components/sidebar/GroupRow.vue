<script setup lang="ts">
import { computed } from 'vue'
import type { MachineId } from '../../api'
import { baseName } from '../../paths'
import type { SessionStatus } from '../../sessions'
import { texts } from '../../texts'
import { openNewConversation } from '../../ui'
import Icon from '../ui/Icon.vue'
import type { IconName } from '../ui/icons'
import StatusMark from '../ui/StatusMark.vue'
import type { Workspace } from './model'

const {
  kind,
  workspace,
  collapsed,
  machine = 'local',
  unusable = false,
} = defineProps<{
  kind: 'project' | 'workspace' | 'status-group' | 'terminal-group' | 'schedules' | 'pinned'
  label: string
  hint?: string | null
  tip?: string
  workspace: Workspace | null
  collapsed: boolean
  count: number | null
  worst: SessionStatus | null
  machine?: MachineId
  unusable?: boolean
}>()
const emit = defineEmits<{ toggle: [] }>()

const ICONS: Record<Workspace['icon'], IconName> = { main: 'home', worktree: 'branch', folder: 'folder' }

const LABEL_TESTS = {
  project: 'project-name',
  workspace: 'workspace-label',
  'status-group': 'status-group-label',
  'terminal-group': 'terminal-group-label',
  schedules: 'schedules-label',
  pinned: 'pinned-label',
} as const
const labelTest = computed(() => LABEL_TESTS[kind])

const newInText = computed(() =>
  workspace ? texts.newConversationIn(baseName(workspace.newIn)) : '',
)
</script>

<template>
  <div class="group/row flex h-7 items-center pr-1 text-[13px] font-medium text-rail-fg">
    <button
      type="button"
      class="flex h-full min-w-0 flex-1 items-center gap-1.5 rounded-md pl-1 text-left hover:bg-rail-raise"
      :aria-expanded="!collapsed"
      :data-tip="tip"
      :data-test="`${kind}-toggle`"
      @click="emit('toggle')"
    >
      <Icon
        name="chevron"
        :size="11"
        class="shrink-0 text-rail-faint transition-transform duration-150 motion-reduce:transition-none"
        :class="collapsed ? '' : 'rotate-90'"
      />
      <span
        v-if="workspace"
        class="inline-grid shrink-0 text-rail-faint"
        :data-icon="workspace.icon"
        :data-test="`${kind}-icon`"
      >
        <Icon :name="ICONS[workspace.icon]" :size="14" />
      </span>
      <slot v-else name="icon" />
      <span class="min-w-0 truncate" :data-test="labelTest">{{ label }}</span>
      <span
        v-if="hint"
        class="min-w-0 shrink truncate font-normal text-rail-faint"
        data-test="project-hint"
        >{{ hint }}</span
      >
      <template v-if="workspace">
        <span
          v-if="workspace.gitUnreadable"
          class="shrink-0 rounded-sm bg-rail-raise px-1 text-[11px] font-normal text-waiting-ink"
          :data-tip="workspace.tip"
          data-test="git-unreadable"
          >{{ texts.cantReadGit }}</span
        >
        <span
          v-if="workspace.missing"
          class="shrink-0 rounded-sm bg-error-tint px-1 text-[11px] font-normal text-error"
          data-test="folder-missing"
          >{{ texts.folderNotFound }}</span
        >
      </template>
      <template v-if="collapsed">
        <span
          v-if="count !== null"
          class="shrink-0 font-mono text-[11px] font-normal text-rail-faint"
          data-test="group-count"
          >{{ count }}</span
        >
        <StatusMark v-if="worst" :status="worst" data-test="group-worst" />
      </template>
    </button>
    <button
      v-if="workspace"
      type="button"
      class="grid size-6 shrink-0 place-items-center rounded-md text-rail-muted opacity-0 group-focus-within/row:opacity-100 group-hover/row:opacity-100 hover:bg-rail-raise hover:text-rail-fg focus-visible:opacity-100 disabled:cursor-not-allowed disabled:text-rail-faint disabled:hover:bg-transparent max-md:opacity-100"
      :aria-label="newInText"
      :data-tip="newInText"
      :disabled="workspace.missing || unusable"
      data-test="new-in-folder"
      @click="openNewConversation({ cwd: workspace.newIn, machine })"
    >
      <Icon name="plus" :size="14" />
    </button>
  </div>
</template>
