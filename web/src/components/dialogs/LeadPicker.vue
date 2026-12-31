<script setup lang="ts">
import { computed, nextTick, onMounted, ref, useId, useTemplateRef, watch } from 'vue'
import type { SessionPlace } from '../../api'
import { machineOf } from '../../machines'
import { kindOf, titleOf } from '../../sessions'
import { leadsToJoin, placeOf } from '../../teams'
import { texts } from '../../texts'
import { matches, whereOf } from '../sidebar/model'
import AgentLogo from '../ui/AgentLogo.vue'
import Icon from '../ui/Icon.vue'

const { moved, busy } = defineProps<{ moved: SessionPlace; busy: boolean }>()
const emit = defineEmits<{ pick: [lead: SessionPlace] }>()

const query = ref('')
const all = computed(() => leadsToJoin(moved))
const rows = computed(() =>
  all.value
    .filter(({ session }) => matches(session, query.value))
    .map((lead) => ({
      key: `${lead.machine}/${lead.session.id}`,
      at: placeOf(lead),
      kind: kindOf(lead.session.agentId, lead.machine),
      title: titleOf(lead.session),
      where: whereOf(lead.session),
      machineName: machineOf(lead.machine)?.name ?? null,
    })),
)

const activeKey = ref<string | null>(null)
const active = computed(() => Math.max(0, rows.value.findIndex((r) => r.key === activeKey.value)))
watch(query, () => (activeKey.value = null))

const listId = `leads-${useId()}`
const optionId = (i: number) => `${listId}-${i}`
const field = useTemplateRef<HTMLInputElement>('field')
const list = useTemplateRef<HTMLElement>('list')
onMounted(async () => {
  await nextTick()
  field.value?.focus()
})

function pick(row: (typeof rows.value)[number] | undefined) {
  if (row && !busy) emit('pick', row.at)
}

async function activate(i: number) {
  const row = rows.value[Math.min(Math.max(i, 0), rows.value.length - 1)]
  if (!row) return
  activeKey.value = row.key
  await nextTick()
  list.value?.querySelector('[aria-selected=true]')?.scrollIntoView({ block: 'nearest' })
}

function onKey(e: KeyboardEvent) {
  if (e.isComposing) return
  if (e.key === 'ArrowDown') void activate(active.value + 1)
  else if (e.key === 'ArrowUp') void activate(active.value - 1)
  else if (e.key === 'Enter') pick(rows.value[active.value])
  else return
  e.preventDefault()
}
</script>

<template>
  <p v-if="all.length === 0" class="text-[13.5px] text-muted" data-test="no-other-lead">
    {{ texts.noOtherLead }}
  </p>
  <div v-else class="flex flex-col gap-2" :aria-busy="busy">
    <input
      ref="field"
      v-model="query"
      type="text"
      role="combobox"
      aria-expanded="true"
      aria-autocomplete="list"
      :aria-controls="listId"
      :aria-activedescendant="rows.length > 0 ? optionId(active) : undefined"
      :aria-label="texts.searchConversations"
      :placeholder="texts.searchConversations"
      class="h-8 w-full rounded-lg border border-line bg-bg px-2.5 text-[13px] text-fg placeholder:text-faint focus:border-accent focus:outline-none"
      data-test="lead-search"
      @keydown="onKey"
    />
    <p v-if="rows.length === 0" class="px-1 text-[13px] text-muted" data-test="no-lead-found">
      {{ texts.noMatching }}
    </p>
    <div
      :id="listId"
      ref="list"
      role="listbox"
      :aria-label="texts.teamsToJoin"
      class="flex flex-col"
      :class="busy ? 'opacity-50' : ''"
      data-test="leads"
      @mousedown.prevent
    >
      <div
        v-for="(row, i) in rows"
        :id="optionId(i)"
        :key="row.key"
        role="option"
        :aria-selected="i === active"
        :aria-disabled="busy"
        class="flex min-w-0 cursor-pointer flex-col gap-0.5 rounded-md px-2.5 py-1.5"
        :class="i === active ? 'bg-sunken' : 'hover:bg-surface-hover'"
        data-test="lead-option"
        @click="pick(row)"
      >
        <span class="truncate text-[13.5px]" data-test="lead-title">{{ row.title }}</span>
        <span class="flex min-w-0 items-center gap-1.5 text-[12px] text-muted">
          <AgentLogo :kind="row.kind" :size="12" class="shrink-0" />
          <span class="truncate">{{ row.where }}</span>
          <span
            v-if="row.machineName !== null"
            class="flex min-w-0 items-center gap-1 rounded-sm bg-sunken px-1"
            data-test="lead-machine"
          >
            <Icon name="server" :size="11" class="shrink-0" />
            <span class="truncate">{{ row.machineName }}</span>
          </span>
        </span>
      </div>
    </div>
  </div>
</template>
