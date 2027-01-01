<script setup lang="ts">
import { computed } from 'vue'
import { setPinned, type MachineId, type Session } from '../../api'
import { canDragConversations, startConversationDrag } from '../../conversationDrag'
import { schedulesFor } from '../../schedules'
import { nextOfFirst } from '../../scheduleWords'
import { kindOf, sessionRoute, titleOf, type SessionStatus } from '../../sessions'
import { hasTeams } from '../../teams'
import { texts } from '../../texts'
import AgentLogo from '../ui/AgentLogo.vue'
import BackgroundCount from './BackgroundCount.vue'
import Icon from '../ui/Icon.vue'
import RailCard from './RailCard.vue'
import { showRight } from '../../workspace/rightView'
import { openSession } from '../../workspace/tabs'
import ScheduleClock from './ScheduleClock.vue'

const {
  session,
  machine = 'local',
  dimmed = false,
  machineName = null,
  now,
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

const draggable = computed(() => (hasTeams() ? canDragConversations() : undefined))

const isInGit = computed(() => ['main', 'worktree'].includes(session.folder.kind))

function openGitChanges() {
  openSession(machine, session.id)
  showRight('git', { machine, id: session.id })
}

const title = computed(() => titleOf(session))
const schedules = computed(() => schedulesFor(machine, session.id))
const next = computed(() => nextOfFirst(schedules.value, now))
const LOGO_PX = 53
const GIT_BUTTON_PX = 24
const COUNT_PX = 34
const MACHINE_PX = 29
const EDGE_PX = 6
const besideClock = computed(() => {
  const hasCount = (session.background ?? []).length > 0
  return (
    LOGO_PX +
    EDGE_PX +
    (isInGit.value ? GIT_BUTTON_PX : 0) +
    (hasCount ? COUNT_PX : 0) +
    (machineName !== null ? MACHINE_PX : 0)
  )
})
const canPin = computed(() => session.lead === null)
</script>

<template>
  <RailCard
    kind="session"
    :id="session.id"
    :machine="machine"
    :to="sessionRoute(machine, session.id)"
    :title="title"
    :name="session.title"
    :placeholder="texts.untitledConversation"
    :state="session.state"
    :status="status"
    :used-at="session.updatedAt"
    :now="now"
    :selected="selected"
    :dimmed="dimmed"
    :can-pin="canPin"
    :pinned="canPin && session.pinnedAt !== null"
    :save-pin="(pinned) => setPinned(session.id, pinned, machine)"
    :close-label="texts.deleteConversation(title)"
    :draggable="draggable"
    @open="openSession(machine, session.id)"
    @drag="startConversationDrag($event, { machine, id: session.id })"
    @close="emit('delete')"
  >
    <template v-if="session.schedule" #mark>
      <span
        class="-mr-1 shrink-0 text-rail-faint"
        role="img"
        :aria-label="texts.openedBySchedule(session.schedule.name)"
        :data-tip="texts.openedBySchedule(session.schedule.name)"
        data-test="session-opened-by"
      >
        <Icon name="clock" :size="12" />
      </span>
    </template>
    <template #line>
      <AgentLogo :kind="kindOf(session.agentId, machine)" :size="12" class="text-rail-faint" />
      <span
        v-if="showWhere"
        class="min-w-0 shrink-[99] truncate"
        :data-tip="session.cwd"
        data-test="session-where"
        >{{ where }}</span
      >
      <span v-else class="min-w-0 shrink-[99] truncate" data-test="session-agent">{{
        session.agentName
      }}</span>
      <span
        v-if="machineName !== null"
        class="flex min-w-0 shrink-[99] items-center gap-1 rounded-sm bg-rail-raise px-1 text-[11px]"
        :data-tip="machineName"
        data-test="session-machine"
      >
        <Icon name="server" :size="11" class="shrink-0 text-rail-faint" />
        <span class="truncate">{{ machineName }}</span>
      </span>
      <BackgroundCount :items="session.background ?? []" />
      <span
        v-if="schedules.length > 0"
        class="invisible flex min-w-0 items-center gap-1 overflow-hidden px-1 text-[11px]"
        aria-hidden="true"
      >
        <Icon name="clock" :size="12" class="shrink-0" /><span class="whitespace-nowrap">{{
          next
        }}</span>
      </span>
    </template>
    <template v-if="isInGit || schedules.length > 0" #corner>
      <ScheduleClock
        v-if="schedules.length > 0"
        class="absolute top-1.5 mt-6"
        :class="isInGit ? 'right-[1.875rem]' : 'right-1.5'"
        :style="{ maxWidth: `calc(100% - ${besideClock}px)` }"
        :schedule="schedules[0]!"
        :next="next"
      />
      <button
        v-if="isInGit"
        type="button"
        class="absolute top-1.5 right-1.5 mt-6 grid size-6 place-items-center rounded-md text-rail-muted hover:bg-rail-active hover:text-rail-fg"
        :aria-label="texts.gitChanges"
        :data-tip="texts.gitChanges"
        data-test="session-git"
        @click="openGitChanges"
      >
        <Icon name="branch" :size="13" />
      </button>
    </template>
    <slot />
  </RailCard>
</template>
