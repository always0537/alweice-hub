<script setup lang="ts">
import { computed, useTemplateRef } from 'vue'
import type { MachineId } from '../../api'
import { useKeptFocus } from '../../keptFocus'
import type { HubAgent } from '../../plugins'
import { viewKinds } from '../../serviceAgents'
import { type Account, problemOf, type Service, setSwitch } from '../../services'
import { texts } from '../../texts'
import ServiceName from './ServiceName.vue'
import SetForProject from './SetForProject.vue'
import SwitchGrid from './SwitchGrid.vue'

const { service, account, machine, project, agents } = defineProps<{
  service: Service
  account: Account
  machine: MachineId
  project: string
  agents: HubAgent[]
}>()

const rowEl = useTemplateRef<HTMLElement>('row')
useKeptFocus(rowEl)

const kinds = computed(() =>
  account.state === 'off' ? [] : viewKinds(account, machine, project, agents),
)
const changed = computed(() => kinds.value.filter(({ isSet }) => isSet))
const hints = computed(() => kinds.value.filter(({ why }) => why !== null))
const error = computed(() => problemOf(account.id, machine, project))
const problem = computed(() => {
  const what = account.problem ?? ''
  return account.state === 'signInAgain' ? `${what} ${texts.signInInAllProjects}`.trim() : what
})

const set = (kind: string, on: boolean | null) =>
  void setSwitch(account.id, { machine, project, kind }, on)
function useDefault() {
  for (const { id } of changed.value) set(id, null)
}
</script>

<template>
  <li
    ref="row"
    tabindex="-1"
    class="flex flex-col gap-2 py-2.5 outline-none"
    :aria-label="service.name"
    :data-test="`service-${service.id}`"
  >
    <div class="grid items-center gap-x-3 gap-y-2 @min-[640px]:grid-cols-[minmax(0,1fr)_auto]">
      <ServiceName :service="service" :account="account">
        <p v-for="one in hints" :key="one.id" data-test="service-kind-hint" :data-kind="one.id">
          {{ one.why }}
        </p>
      </ServiceName>
      <SwitchGrid
        v-if="kinds.length > 0"
        of="service"
        kinds
        :label="texts.serviceAgents(service.name)"
        :switches="kinds"
        @change="set"
      />
    </div>
    <p
      v-if="account.state === 'off'"
      class="text-xs break-words text-muted"
      data-test="service-not-connected"
    >
      {{ texts.connectInAllProjects }}
    </p>
    <p v-if="problem !== ''" class="text-xs break-words text-error" data-test="service-problem">
      {{ problem }}
    </p>
    <SetForProject
      v-if="changed.length > 0"
      of="service"
      :kinds="changed.map(({ name }) => name)"
      @use-default="useDefault"
    />
    <p
      v-if="error !== null"
      class="text-xs break-words whitespace-pre-line text-error"
      role="alert"
      data-test="service-error"
    >
      {{ error }}
    </p>
  </li>
</template>
