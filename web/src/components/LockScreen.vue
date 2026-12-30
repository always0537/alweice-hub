<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref } from 'vue'
import { useRouter } from 'vue-router'
import { ApiError, unlock, Unreachable } from '../api'
import { checkWhileLocked, lockState, markUnlocked } from '../lock'
import { signOut } from '../signOut'
import { texts } from '../texts'
import Btn from './ui/Btn.vue'

const POLL_MS = 20_000
const RETRY_MS = 5_000

defineSlots<{
  passkey(props: {
    unlocked: () => Promise<void>
    fail: (message: string) => void
    usePassword: () => void
  }): unknown
}>()

const router = useRouter()
const password = ref('')
const error = ref('')
const busy = ref(false)
const unreachable = ref(false)
const passwordChosen = ref(false)
const input = ref<HTMLInputElement | null>(null)

const passkeyFirst = computed(
  () => lockState.device?.passkey === true && lockState.device.passkeyAvailable === 'yes',
)
const showPassword = computed(() => !passkeyFirst.value || passwordChosen.value)

function usePassword() {
  passwordChosen.value = true
  void nextTick(() => input.value?.focus())
}

function fail(message: string) {
  error.value = message
}

const slotProps = { unlocked: markUnlocked, fail, usePassword }

let timer: ReturnType<typeof setTimeout> | undefined
let gone = false

function schedule() {
  clearTimeout(timer)
  if (gone) return
  timer = setTimeout(poll, unreachable.value ? RETRY_MS : POLL_MS)
}

async function poll() {
  const reached = await checkWhileLocked()
  if (gone) return
  unreachable.value = !reached
  schedule()
}

async function submit() {
  if (busy.value) return
  busy.value = true
  error.value = ''
  try {
    await unlock(password.value)
    password.value = ''
    unreachable.value = false
    await markUnlocked()
  } catch (e) {
    if (e instanceof Unreachable) {
      unreachable.value = true
      schedule()
    } else if (e instanceof ApiError && e.code !== 'UNLOCK_SIGNED_OUT') {
      error.value = e.message
      password.value = ''
    }
  } finally {
    busy.value = false
  }
}

onMounted(() => {
  document.title = texts.appName
  schedule()
})
onBeforeUnmount(() => {
  gone = true
  clearTimeout(timer)
})
</script>

<template>
  <main class="grid min-h-dvh place-items-center bg-bg px-6 py-10 text-fg" data-test="lock-screen">
    <section class="flex w-[min(320px,100%)] flex-col gap-3">
      <h1 class="text-lg font-semibold">{{ texts.lockedTitle }}</h1>
      <p v-if="lockState.device" class="text-fg-2" data-test="lock-device-name">
        {{ lockState.device.name }}
      </p>
      <div v-if="!showPassword" class="flex flex-col items-start gap-3">
        <slot name="passkey" v-bind="slotProps" />
        <button
          type="button"
          class="text-accent hover:underline"
          data-test="lock-use-password"
          @click="usePassword"
        >
          {{ texts.usePasswordInstead }}
        </button>
      </div>
      <form v-else class="flex flex-col gap-3" @submit.prevent="submit">
        <label for="lock-password" class="font-medium">{{ texts.passwordLabel }}</label>
        <!-- Not saved by the browser: filled in, it would let anyone with the device in. -->
        <input
          id="lock-password"
          ref="input"
          v-model="password"
          type="password"
          autocomplete="off"
          autofocus
          class="h-9 rounded-lg border border-line bg-surface px-3 text-fg focus:border-accent"
          data-test="lock-password"
        />
        <Btn type="submit" variant="primary" :disabled="busy" class="self-start" data-test="lock-unlock">
          {{ texts.unlock }}
        </Btn>
      </form>
      <p class="min-h-[1.5em] text-error" role="alert" data-test="lock-error">{{ error }}</p>
      <p class="min-h-[1.5em] text-fg-2" role="status">
        <span v-if="unreachable" data-test="lock-unreachable">{{ texts.lockUnreachable }}</span>
      </p>
      <Btn class="self-start" data-test="lock-sign-out" @click="signOut(router)">
        {{ texts.signOut }}
      </Btn>
    </section>
  </main>
</template>
