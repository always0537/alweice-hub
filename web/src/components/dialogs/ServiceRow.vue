<script setup lang="ts">
import { computed, ref, useId, useTemplateRef } from 'vue'
import type { MachineId } from '../../api'
import { useKeptFocus } from '../../keptFocus'
import { useNow } from '../../now'
import type { HubAgent } from '../../plugins'
import { viewAgents } from '../../serviceAgents'
import {
  browser,
  connectService,
  disconnectService,
  problemOf,
  type Service,
  servicesState,
  setSwitch,
} from '../../services'
import { texts } from '../../texts'
import { ago } from '../../time'
import Btn from '../ui/Btn.vue'
import ServiceName from './ServiceName.vue'
import ServiceTools from './ServiceTools.vue'
import SwitchGrid from './SwitchGrid.vue'

const { service, machine, agents, open } = defineProps<{
  service: Service
  machine: MachineId
  agents: HubAgent[]
  open: boolean
}>()
const emit = defineEmits<{ toggle: [] }>()

const rowEl = useTemplateRef<HTMLElement>('row')
useKeptFocus(rowEl)

const now = useNow(30_000)
const isConnected = computed(() => service.state === 'connected')
const button = computed(() => {
  if (isConnected.value) return texts.disconnectService
  return service.state === 'off' ? texts.connectService : texts.signInAgain
})
const isSigningIn = computed(() => servicesState.signingIn?.service === service.id)
const error = computed(() => problemOf(service.id, machine, null))
const switches = computed(() =>
  service.state === 'off' ? [] : viewAgents(service, machine, agents),
)
// A service that refuses the address does not send the browser back: said before Connect.
const origin = browser.origin()
const isLocal = ['localhost', '127.0.0.1'].includes(new URL(origin).hostname)

const app = computed(() => (isConnected.value ? null : service.app))
const typedClientId = ref<string | null>(null)
const clientId = computed({
  get: () => typedClientId.value ?? app.value?.clientId ?? '',
  set: (typed) => (typedClientId.value = typed),
})
const typedSecret = ref('')
const needsSecret = computed(() => typeof app.value?.hasSecret === 'boolean')
const isSecretSaved = computed(
  () => app.value?.hasSecret === true && clientId.value.trim() === app.value.clientId,
)
const lacksSecret = computed(
  () => needsSecret.value && !isSecretSaved.value && typedSecret.value.trim() === '',
)
const lacksApp = computed(
  () => app.value !== null && (clientId.value.trim() === '' || lacksSecret.value),
)
const clientIdInput = useId()
const secretInput = useId()
const appHint = useId()

function press() {
  if (isConnected.value) void disconnectService(service.id)
  else if (app.value) connectWithApp()
  else void connectService(service.id)
}

function connectWithApp() {
  const sent = typedSecret.value
  const entered = { clientId: clientId.value.trim(), clientSecret: sent.trim() || undefined }
  void connectService(service.id, entered, () => {
    if (typedSecret.value === sent) typedSecret.value = ''
  })
}

const turn = (agent: string, on: boolean) =>
  void setSwitch(service.id, { machine, agent }, on)

const listProblem = computed(() => {
  const { listProblem: why, listedAt } = service
  if (why === null) return null
  return texts.couldntUpdateTools(why, listedAt === null ? null : ago(listedAt, now.value))
})
const toolsId = useId()
const groups = computed(() => [
  { id: 'read' as const, tools: service.tools.filter((t) => t.readOnly) },
  { id: 'write' as const, tools: service.tools.filter((t) => !t.readOnly) },
])
</script>

<template>
  <li
    ref="row"
    tabindex="-1"
    class="flex flex-col gap-2 py-2.5 outline-none"
    :aria-label="service.name"
    :data-test="`service-${service.id}`"
  >
    <div
      class="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-x-3 gap-y-2"
      :class="switches.length > 0 && '@min-[640px]:grid-cols-[minmax(0,1fr)_auto_160px] @min-[640px]:gap-x-2.5'"
    >
      <ServiceName class="col-start-1 row-start-1" :service="service" />
      <SwitchGrid
        v-if="switches.length > 0"
        class="col-span-2 row-start-2 @min-[640px]:col-span-1 @min-[640px]:col-start-2 @min-[640px]:row-start-1"
        of="service"
        :label="texts.serviceAgents(service.name)"
        :switches="switches"
        @change="turn"
      />
      <div class="col-start-2 row-start-1 flex justify-end @min-[640px]:-col-end-1 @min-[640px]:col-start-auto">
        <Btn
          size="sm"
          :disabled="isSigningIn || lacksApp || servicesState.busy.has(service.id)"
          data-test="service-button"
          @click="press"
        >
          {{ button }}
        </Btn>
      </div>
    </div>
    <div v-if="app !== null" class="flex flex-col gap-1" data-test="service-app">
      <label :for="clientIdInput" class="text-[13px] font-medium text-fg-2">
        {{ texts.clientId }}
      </label>
      <input
        :id="clientIdInput"
        v-model="clientId"
        class="h-8 w-full min-w-0 rounded-lg border border-line bg-bg px-2.5 text-[13px] text-fg focus:border-accent focus:outline-none"
        :aria-describedby="appHint"
        autocomplete="off"
        autocapitalize="off"
        spellcheck="false"
        data-test="service-client-id"
      />
      <template v-if="needsSecret">
        <label :for="secretInput" class="text-[13px] font-medium text-fg-2">
          {{ texts.clientSecret }}
        </label>
        <input
          :id="secretInput"
          v-model="typedSecret"
          type="password"
          class="h-8 w-full min-w-0 rounded-lg border border-line bg-bg px-2.5 text-[13px] text-fg focus:border-accent focus:outline-none"
          :aria-describedby="appHint"
          :placeholder="isSecretSaved ? texts.clientSecretSaved : undefined"
          autocomplete="new-password"
          data-test="service-client-secret"
        />
      </template>
      <p
        :id="appHint"
        class="text-xs break-words text-muted"
        data-test="service-app-hint"
      >
        {{ app.hint }}
      </p>
    </div>
    <p
      v-if="!isConnected && service.signInHint !== null"
      class="text-xs break-words text-muted"
      data-test="service-sign-in-hint"
    >
      {{ service.signInHint }}
    </p>
    <p
      v-if="!isConnected && !isLocal"
      class="text-xs break-words text-muted"
      data-test="service-address"
    >
      {{ texts.serviceAddressRefused(service.name, origin) }}
    </p>
    <p v-if="isSigningIn" class="text-xs" role="status" data-test="service-signing-in">
      {{ texts.signingInToService }}
    </p>
    <p
      v-if="service.problem !== null"
      class="text-xs break-words text-error"
      data-test="service-problem"
    >
      {{ service.problem }}
    </p>
    <p
      v-if="error !== null"
      class="text-xs break-words whitespace-pre-line text-error"
      role="alert"
      data-test="service-error"
    >
      {{ error }}
    </p>
    <p
      v-if="listProblem !== null"
      class="text-xs break-words text-error"
      data-test="service-list-problem"
    >
      {{ listProblem }}
    </p>
    <template v-if="service.tools.length > 0">
      <Btn
        class="self-start"
        size="sm"
        :aria-expanded="open"
        :aria-controls="open ? toolsId : undefined"
        data-test="service-tools-button"
        @click="emit('toggle')"
      >
        {{ texts.serviceTools(service.tools.length) }}
      </Btn>
      <div
        v-if="open"
        :id="toolsId"
        class="scroll-thin flex max-h-80 scroll-pt-14 flex-col gap-3 overflow-y-auto rounded-lg border border-line px-3"
        data-test="service-tools"
      >
        <template v-for="{ id, tools } in groups" :key="id">
          <ServiceTools v-if="tools.length > 0" :service="service.id" :group="id" :tools="tools" />
        </template>
      </div>
    </template>
  </li>
</template>
