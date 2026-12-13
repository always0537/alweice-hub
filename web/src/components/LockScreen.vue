<script setup lang="ts">
// The lock screen (PRD-27): the whole page while this device is locked. It shows only the Hub's
// name, this device's name, a way to unlock and Sign out. The password form unlocks; with a
// passkey registered and usable at this address, the `passkey` slot (filled by App) comes first,
// with "Use password instead". While locked it reads the auth state quietly every 20 seconds:
// signed out or unlocked elsewhere shows at once. A core it cannot reach shows a line of its
// own, and the reading goes on every 5 seconds until it answers; the app's "Can't reach" page
// is never shown from here.
import { computed, nextTick, onBeforeUnmount, onMounted, ref } from 'vue'
import { useRouter } from 'vue-router'
import { ApiError, unlock, Unreachable } from '../api'
import { checkWhileLocked, lockState, markUnlocked } from '../lock'
import { signOut } from '../signOut'
import { texts } from '../texts'
import Btn from './ui/Btn.vue'

/** How often the auth state is read while locked. */
const POLL_MS = 20_000
/** How often it is read while the core cannot be reached. */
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

/** A passkey is registered and can be used here: the slot first. */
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

/** Reads the auth state after the wait that fits: 5 seconds while unreachable, else 20. */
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
      // The core's own words, with the attempts left.
      error.value = e.message
      password.value = ''
    }
    // UNLOCK_SIGNED_OUT: the app is already on /login, saying why.
  } finally {
    busy.value = false
  }
}

onMounted(() => {
  // Nothing of a conversation, the tab's title included.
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
        <!-- Not saved by the browser: one filled in without asking who is there would let anyone
          with the device in (decision 23). -->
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
      <!-- Each line keeps its height, so nothing moves when it fills or empties. -->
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
