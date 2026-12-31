<script setup lang="ts">
import { computed, ref, useTemplateRef } from 'vue'
import { ApiError, setPinned, Unreachable, type MachineId, type Session } from '../../api'
import { canDragConversations, startConversationDrag } from '../../conversationDrag'
import { kindOf, sessionRoute, titleOf, type SessionStatus } from '../../sessions'
import { hasTeams } from '../../teams'
import { texts } from '../../texts'
import { ago } from '../../time'
import AgentLogo from '../ui/AgentLogo.vue'
import BackgroundCount from './BackgroundCount.vue'
import Icon from '../ui/Icon.vue'
import RenameField from '../ui/RenameField.vue'
import StatusMark from '../ui/StatusMark.vue'
import { useRename } from '../../useRename'
import { showRight } from '../../workspace/rightView'
import { openSession } from '../../workspace/tabs'

const {
  session,
  machine = 'local',
  status,
  showWhere,
  where,
  selected,
  now,
  dimmed = false,
  machineName = null,
} = defineProps<{
  session: Session
  machine?: MachineId
  status: SessionStatus
  showWhere: boolean
  where: string
  selected: boolean
  now: number
  dimmed?: boolean
  machineName?: string | null
}>()
const emit = defineEmits<{ delete: [] }>()

function open(e: MouseEvent) {
  if (e.button !== 0 || e.ctrlKey || e.shiftKey || e.altKey || e.metaKey) return
  e.preventDefault()
  openSession(machine, session.id)
}

const draggable = computed(() => (hasTeams() ? canDragConversations() : undefined))

const isInGit = computed(() => ['main', 'worktree'].includes(session.folder.kind))

function openGitChanges() {
  openSession(machine, session.id)
  showRight('git', { machine, id: session.id })
}

const title = computed(() => titleOf(session))
const canPin = computed(() => session.lead === null)
const pinned = computed(() => canPin.value && session.pinnedAt !== null)

const pinning = ref(false)
const pinError = ref('')

async function togglePin() {
  pinError.value = ''
  pinning.value = true
  try {
    await setPinned(session.id, !pinned.value, machine)
  } catch (e) {
    if (e instanceof ApiError) pinError.value = e.message
    else if (!(e instanceof Unreachable)) throw e
  } finally {
    pinning.value = false
  }
}

const renameButton = useTemplateRef<HTMLButtonElement>('renameButton')
const rename = useRename(
  () => session.id,
  () => renameButton.value,
  () => machine,
)
const { editing: renaming, busy: renameBusy, error: renameError } = rename

const cardClass = computed(() => {
  if (selected) return 'border-accent bg-accent-tint shadow-[inset_3px_0_0_var(--accent)]'
  if (status === 'waiting') return 'border-waiting-border bg-rail-raise hover:border-waiting'
  return 'border-rail-line hover:border-line-strong hover:bg-rail-raise'
})

const titleClass = computed(() => {
  if (selected) return 'font-medium text-rail-fg'
  if (status === 'waiting') return 'font-medium text-rail-waiting-fg'
  if (status === 'ended') return 'text-rail-faint'
  return 'text-rail-fg'
})

const btn =
  'absolute top-1.5 grid size-6 place-items-center rounded-md text-rail-muted hover:bg-rail-active disabled:cursor-wait'
const onHover =
  'opacity-0 group-focus-within:opacity-100 group-hover:opacity-100 focus-visible:opacity-100 max-md:opacity-100'
</script>

<template>
  <li class="group relative" :class="dimmed ? 'opacity-55' : ''" :data-offline="dimmed || undefined">
    <RouterLink
      :to="sessionRoute(machine, session.id)"
      class="flex w-full flex-col gap-1 rounded-lg border px-2.5 py-2 text-left text-[13px] transition-colors duration-100 motion-reduce:transition-none"
      :class="cardClass"
      :aria-current="selected ? 'page' : undefined"
      :data-state="session.state"
      :data-status="status"
      data-test="session"
      :draggable="draggable"
      @click.capture="open"
      @dragstart="startConversationDrag($event, { machine, id: session.id })"
    >
      <span class="flex w-full items-center gap-2">
        <StatusMark :status="status" />
        <span class="min-w-0 flex-1 truncate" :class="titleClass" data-test="session-title">{{
          title
        }}</span>
        <span
          class="min-w-10 shrink-0 text-right font-mono text-[11px] text-rail-faint group-focus-within:invisible group-hover:invisible md:group-focus-within:mr-[1.625rem] md:group-hover:mr-[1.625rem]"
          :class="[
            canPin ? 'max-md:mr-[4.625rem]' : 'max-md:mr-[3rem]',
            pinned ? 'mr-6' : '',
            renaming ? 'invisible' : '',
          ]"
          data-test="session-time"
          >{{ ago(session.updatedAt, now) }}</span
        >
      </span>
      <span
        class="flex w-full min-w-0 items-center gap-1.5 pl-[18px] text-[11.5px] text-rail-muted"
        :class="isInGit ? 'pr-5' : ''"
      >
        <AgentLogo :kind="kindOf(session.agentId, machine)" :size="12" class="text-rail-faint" />
        <span
          v-if="showWhere"
          class="min-w-0 truncate"
          :data-tip="session.cwd"
          data-test="session-where"
          >{{ where }}</span
        >
        <span v-else class="min-w-0 truncate" data-test="session-agent">{{
          session.agentName
        }}</span>
        <span
          v-if="machineName !== null"
          class="flex min-w-0 shrink items-center gap-1 rounded-sm bg-rail-raise px-1 text-[11px]"
          :data-tip="machineName"
          data-test="session-machine"
        >
          <Icon name="server" :size="11" class="shrink-0 text-rail-faint" />
          <span class="truncate">{{ machineName }}</span>
        </span>
        <BackgroundCount :items="session.background ?? []" />
      </span>
    </RouterLink>
    <button
      v-if="isInGit"
      type="button"
      :class="[btn, 'right-1.5 mt-6 hover:text-rail-fg']"
      :aria-label="texts.gitChanges"
      :data-tip="texts.gitChanges"
      data-test="session-git"
      @click="openGitChanges"
    >
      <Icon name="branch" :size="13" />
    </button>
    <RenameField
      v-if="renaming"
      class="absolute top-1.5 right-[5.125rem] left-[calc(0.625rem+1px+18px)] h-6 rounded-md border border-line-strong bg-rail-raise px-1.5 text-[13px] text-rail-fg focus:border-accent focus:outline-none"
      :value="session.title"
      :placeholder="texts.untitledConversation"
      :busy="renameBusy"
      @save="rename.save"
      @cancel="rename.cancel"
    />
    <button
      ref="renameButton"
      type="button"
      :class="[btn, onHover, canPin ? 'right-[3.625rem]' : 'right-8', 'hover:text-rail-fg']"
      :aria-label="texts.rename"
      :data-tip="texts.rename"
      :disabled="renameBusy"
      data-test="rename-session"
      @click="rename.start"
    >
      <Icon name="pencil" :size="13" />
    </button>
    <button
      type="button"
      :class="[btn, onHover, canPin ? 'right-8' : 'right-1.5', 'hover:text-error']"
      :aria-label="texts.deleteConversation(title)"
      :data-tip="texts.deleteConversation(title)"
      data-test="delete-session"
      @click="emit('delete')"
    >
      <Icon name="close" :size="13" />
    </button>
    <button
      v-if="canPin"
      type="button"
      :class="[btn, pinned ? 'text-rail-fg' : onHover, 'right-1.5 hover:text-rail-fg']"
      :aria-label="pinned ? texts.unpin : texts.pin"
      :data-tip="pinned ? texts.unpin : texts.pin"
      :disabled="pinning"
      data-test="pin-session"
      @click="togglePin"
    >
      <Icon :name="pinned ? 'pinFilled' : 'pin'" :size="13" />
    </button>
    <p
      v-if="pinError"
      class="px-2.5 pt-1 text-[11.5px] text-error"
      role="alert"
      data-test="pin-error"
    >
      {{ pinError }}
    </p>
    <p
      v-if="renameError"
      class="px-2.5 pt-1 text-[11.5px] text-error"
      role="alert"
      data-test="rename-error"
    >
      {{ renameError }}
    </p>
    <slot />
  </li>
</template>
