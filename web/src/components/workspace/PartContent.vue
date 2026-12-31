<script lang="ts">
import { shallowReactive } from 'vue'

const drawnBy = shallowReactive(new Map<string, symbol>())
</script>

<script setup lang="ts">
import {
  computed,
  defineAsyncComponent,
  onUnmounted,
  provide,
  watchEffect,
  watchPostEffect,
} from 'vue'
import { useRoute } from 'vue-router'
import { conversationGone } from '../../gone'
import { machineOf, machinesState } from '../../machines'
import { selectedMachine, selectedSessionId, selectedTerminalId } from '../../selected'
import { sessionsOf } from '../../sessions'
import { terminalOf, terminalsOf } from '../../terminals'
import { texts } from '../../texts'
import { myWant } from '../../windows/records'
import { inCurrentPartKey } from '../../workspace/partContext'
import {
  activeTab,
  fileLinkState,
  type PartView,
  replacedTabs,
  steppingOver,
  tabKey,
  waitingElsewhere,
} from '../../workspace/tabs'
import type { MachineId } from '../../api'
import ConversationView from '../conversation/ConversationView.vue'
import EmptyState from '../EmptyState.vue'
import DiffTab from '../files/DiffTab.vue'
import FileTab from '../files/FileTab.vue'

const TerminalTab = defineAsyncComponent(() => import('../terminal/TerminalTab.vue'))

const props = defineProps<{ part: PartView; current: boolean }>()
const route = useRoute()
provide(
  inCurrentPartKey,
  computed(() => props.current),
)

const tab = computed(() => (props.current ? activeTab.value : props.part.active))

const me = Symbol()
const key = computed(() => (tab.value === null ? null : tabKey(tab.value)))
const waits = computed(() => key.value !== null && drawnBy.get(key.value) !== me)
watchEffect(() => {
  if (key.value !== null && !drawnBy.has(key.value)) drawnBy.set(key.value, me)
})
function release(kept: string | null) {
  for (const [k, by] of [...drawnBy]) if (by === me && k !== kept) drawnBy.delete(k)
}
watchPostEffect(() => release(key.value))
onUnmounted(() => release(null))

const file = computed(() => (tab.value?.kind === 'file' ? tab.value : null))
const terminal = computed(() => (tab.value?.kind === 'terminal' ? tab.value : null))
const diff = computed(() => (tab.value?.kind === 'diff' ? tab.value : null))
const conversation = computed(() => (tab.value?.kind === 'session' ? tab.value : null))

const machineGone = (m: MachineId) => machinesState.loaded && !machinesState.order.includes(m)

function conversationState(m: MachineId, id: string): 'loading' | 'conversation' | 'empty' {
  if (machineGone(m)) return 'empty'
  const list = sessionsOf(m).sessions
  if (list === null) return 'loading'
  return list.some((s) => s.id === id) ? 'conversation' : 'empty'
}

function terminalState(m: MachineId, id: string): 'loading' | 'terminal' | 'empty' {
  if (machineGone(m)) return 'empty'
  const { terminals, supported } = terminalsOf(m)
  if (terminals !== null) return terminalOf(m, id) ? 'terminal' : 'empty'
  const machine = machineOf(m)
  if (machine?.state === 'offline') return 'terminal'
  return !supported && machine?.state === 'connected' ? 'empty' : 'loading'
}

function addressState(): 'loading' | 'empty' | 'link-gone' | 'address' {
  if (route.path === '/') return myWant() === null ? 'empty' : 'loading'
  if (typeof route.params.code === 'string') {
    if (machineGone(typeof route.params.machine === 'string' ? route.params.machine : 'local')) {
      return 'empty'
    }
    if (fileLinkState.state === 'gone') return 'link-gone'
    return fileLinkState.state === 'none' ? 'empty' : 'loading'
  }
  const terminalId = selectedTerminalId(route)
  if (terminalId !== null) {
    return terminalState(selectedMachine(route), terminalId) === 'loading' ? 'loading' : 'empty'
  }
  const id = selectedSessionId(route)
  if (id === null) return 'address'
  return conversationState(selectedMachine(route), id) === 'loading' ? 'loading' : 'empty'
}

const content = computed(() => {
  if (waits.value) return 'waits'
  if (file.value) return 'file'
  if (diff.value) return 'diff'
  if (props.current && (waitingElsewhere.value || steppingOver.value)) return 'loading'
  if (terminal.value) return terminalState(terminal.value.machine, terminal.value.id)
  if (conversation.value) return conversationState(conversation.value.machine, conversation.value.id)
  return props.current ? addressState() : 'empty'
})
const saysGone = computed(() => props.current && conversationGone.value)
</script>

<template>
  <section
    class="@container/part flex min-h-0 min-w-0 flex-1 flex-col"
    :data-part="part.id"
    :data-current="current || undefined"
  >
    <div
      tabindex="-1"
      class="flex min-h-0 min-w-0 flex-1 flex-col focus:outline-none"
      data-part-content
      data-test="content"
    >
      <p
        v-if="saysGone && ['conversation', 'file', 'diff'].includes(content)"
        role="status"
        class="shrink-0 px-6 pt-6 text-center text-[13.5px] text-muted"
        data-test="conversation-gone"
      >
        {{ texts.conversationGone }}
      </p>
      <ConversationView
        v-if="conversation && content === 'conversation'"
        :machine="conversation.machine"
        :id="conversation.id"
        :part="part.id"
      />
      <FileTab
        v-else-if="file && content === 'file'"
        :key="`${replacedTabs} ${tabKey(file)}`"
        :machine="file.machine"
        :path="file.path"
        :line="file.line"
      />
      <TerminalTab
        v-else-if="terminal && content === 'terminal'"
        :key="tabKey(terminal)"
        :machine="terminal.machine"
        :id="terminal.id"
      />
      <DiffTab v-else-if="diff && content === 'diff'" :key="JSON.stringify(diff)" :tab="diff" />
      <div v-else class="min-h-0 flex-1 overflow-y-auto">
        <p
          v-if="saysGone && content === 'empty'"
          role="status"
          class="px-6 pt-6 text-center text-[13.5px] text-muted"
          data-test="conversation-gone"
        >
          {{ texts.conversationGone }}
        </p>
        <EmptyState v-if="current && content === 'empty'" />
        <p v-else-if="content === 'loading'" class="p-6 text-[13.5px] text-muted" data-test="content-loading">
          {{ texts.loading }}
        </p>
        <p v-else-if="content === 'link-gone'" class="p-6 text-[13.5px] text-muted" data-test="link-gone">
          {{ texts.linkGone }}
        </p>
        <RouterView v-else-if="content === 'address'" />
      </div>
    </div>
  </section>
</template>
