<script lang="ts">
import { shallowReactive } from 'vue'

/**
 * Which part draws each tab. A tab that moves to another part is drawn there only once its view in
 * the part it left is gone: a view keeps where it was, and what was typed, as it goes, and the next
 * one starts from that. All in one update, so the page never shows the part empty.
 */
const drawnBy = shallowReactive(new Map<string, symbol>())
</script>

<script setup lang="ts">
// What one part of the main area shows (PRD-42): its current tab, a conversation or a file.
//
// Only the current part looks beyond its own tab, as the address is that part's:
// - While another window is asked about the address's tab, or the address is being stepped over,
//   it shows Loading….
// - Without a current tab it shows what the address says: the empty state on `/`, or Loading… in
//   a new window whose tab is still to come from another one (windows/move.ts). A conversation's
//   address: Loading… until the list is there, then the empty state, as one on the list would have
//   its tab (or another window has it). A file's: Loading… while its code is read, "This link no
//   longer works." when the code does not work (or is another machine's), the empty state once its
//   machine is removed. `/agents` draws nothing: it opens Agent settings and goes to `/`.
// - "That conversation no longer exists." (gone.ts) shows above any of these but Loading… and a
//   link that no longer works.
//
// A conversation that goes closes its tab (workspace/tabs.ts); one from a notification keeps it
// while the list is read again, with the empty state meanwhile.
import { computed, onUnmounted, provide, watchEffect, watchPostEffect } from 'vue'
import { useRoute } from 'vue-router'
import { conversationGone } from '../../gone'
import { machinesState } from '../../machines'
import { selectedMachine, selectedSessionId } from '../../selected'
import { sessionsOf } from '../../sessions'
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
import FileTab from '../files/FileTab.vue'

const props = defineProps<{ part: PartView; current: boolean }>()
const route = useRoute()
provide(
  inCurrentPartKey,
  computed(() => props.current),
)

// The current part keeps its `active` while the address has no tab: then it is not to be shown.
const tab = computed(() => (props.current ? activeTab.value : props.part.active))

const me = Symbol()
const key = computed(() => (tab.value === null ? null : tabKey(tab.value)))
/** Another part still draws the tab. */
const waits = computed(() => key.value !== null && drawnBy.get(key.value) !== me)
watchEffect(() => {
  if (key.value !== null && !drawnBy.has(key.value)) drawnBy.set(key.value, me)
})
function release(kept: string | null) {
  for (const [k, by] of [...drawnBy]) if (by === me && k !== kept) drawnBy.delete(k)
}
// After the update: the view of the tab left is gone by then.
watchPostEffect(() => release(key.value))
onUnmounted(() => release(null))

const file = computed(() => (tab.value?.kind === 'file' ? tab.value : null))
const conversation = computed(() => (tab.value?.kind === 'session' ? tab.value : null))

const machineGone = (m: MachineId) => machinesState.loaded && !machinesState.order.includes(m)

function conversationState(m: MachineId, id: string): 'loading' | 'conversation' | 'empty' {
  if (machineGone(m)) return 'empty'
  const list = sessionsOf(m).sessions
  if (list === null) return 'loading'
  return list.some((s) => s.id === id) ? 'conversation' : 'empty'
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
  const id = selectedSessionId(route)
  if (id === null) return 'address'
  return conversationState(selectedMachine(route), id) === 'loading' ? 'loading' : 'empty'
}

const content = computed(() => {
  if (waits.value) return 'waits'
  if (file.value) return 'file'
  if (props.current && (waitingElsewhere.value || steppingOver.value)) return 'loading'
  if (conversation.value) return conversationState(conversation.value.machine, conversation.value.id)
  return props.current ? addressState() : 'empty'
})
const saysGone = computed(() => props.current && conversationGone.value)
</script>

<template>
  <!-- `data-current`: where `focusContent` (workspace/layout.ts) finds the current part. -->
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
        v-if="saysGone && (content === 'conversation' || content === 'file')"
        role="status"
        class="shrink-0 px-6 pt-6 text-center text-[13.5px] text-muted"
        data-test="conversation-gone"
      >
        {{ texts.conversationGone }}
      </p>
      <!-- A conversation and a file scroll themselves. -->
      <ConversationView
        v-if="conversation && content === 'conversation'"
        :machine="conversation.machine"
        :id="conversation.id"
        :part="part.id"
      />
      <!-- A new view for each file, so nothing of one shows in another, also when a file was
           renamed to the path of the one shown. -->
      <FileTab
        v-else-if="file && content === 'file'"
        :key="`${replacedTabs} ${tabKey(file)}`"
        :machine="file.machine"
        :path="file.path"
        :line="file.line"
      />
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
