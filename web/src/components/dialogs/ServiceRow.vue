<script setup lang="ts">
// One service of Services (PRD-72): whether it is connected and as whom, signing in and out, and its
// tools, which show when asked for.
import { computed, useId } from 'vue'
import { useNow } from '../../now'
import {
  browser,
  connectService,
  disconnectService,
  type Service,
  servicesState,
} from '../../services'
import { texts } from '../../texts'
import { ago } from '../../time'
import Btn from '../ui/Btn.vue'
import ServiceName from './ServiceName.vue'
import ServiceTools from './ServiceTools.vue'

const { service, open } = defineProps<{
  service: Service
  /** Its tools are shown. */
  open: boolean
}>()
const emit = defineEmits<{ toggle: [] }>()

const now = useNow(30_000)
const isConnected = computed(() => service.state === 'connected')
const button = computed(() => {
  if (isConnected.value) return texts.disconnectService
  return service.state === 'off' ? texts.connectService : texts.signInAgain
})
const isSigningIn = computed(() => servicesState.signingIn?.service === service.id)
const error = computed(() => servicesState.problems.get(service.id)?.text ?? null)
// Said before Connect is pressed: a service that refuses the address does not send the browser back.
const origin = browser.origin()
const isLocal = ['localhost', '127.0.0.1'].includes(new URL(origin).hostname)

function press() {
  if (isConnected.value) void disconnectService(service.id)
  else void connectService(service.id)
}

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
    class="flex flex-col gap-2 py-2.5"
    :aria-label="service.name"
    :data-test="`service-${service.id}`"
  >
    <div class="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-x-3 gap-y-2">
      <ServiceName class="col-start-1 row-start-1" :service="service" />
      <div class="col-start-2 row-start-1 flex justify-end">
        <Btn
          size="sm"
          :disabled="isSigningIn || servicesState.busy.has(service.id)"
          data-test="service-button"
          @click="press"
        >
          {{ button }}
        </Btn>
      </div>
    </div>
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
      class="text-xs break-words text-error"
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
      <div v-if="open" :id="toolsId" class="flex flex-col gap-3">
        <template v-for="{ id, tools } in groups" :key="id">
          <ServiceTools v-if="tools.length > 0" :service="service.id" :group="id" :tools="tools" />
        </template>
      </div>
    </template>
  </li>
</template>
