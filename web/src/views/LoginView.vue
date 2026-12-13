<script setup lang="ts">
import { ref } from 'vue'
import { useRouter } from 'vue-router'
import { ApiError, login } from '../api'
import { lockState } from '../lock'
import { session } from '../session'
import { loadState } from '../state'
import { texts } from '../texts'
import { openPasskeyPrompt } from '../ui'
import Btn from '../components/ui/Btn.vue'

const router = useRouter()
const password = ref('')
const error = ref('')
const busy = ref(false)

async function submit() {
  if (busy.value) return
  busy.value = true
  error.value = ''
  try {
    await login(password.value)
    password.value = ''
    session.signedOutNotice = null
    await loadState(true)
    if (!session.signedIn) return
    await router.replace('/')
    // Asked once, now: a device that can use fingerprint unlock and has none (PRD-27 decision 9).
    // Loading the page again does not ask.
    const device = lockState.device
    if (device?.passkeyAvailable === 'yes' && !device.passkey) openPasskeyPrompt()
  } catch (e) {
    if (e instanceof ApiError && e.code !== 'NO_PASSWORD') error.value = e.message
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <section>
    <p v-if="!session.passwordSet" data-test="no-password">{{ texts.noPassword }}</p>
    <form v-else class="flex flex-col gap-3" @submit.prevent="submit">
      <p
        v-if="session.signedOutNotice"
        class="rounded-lg border border-line bg-surface px-3 py-2 text-fg-2"
        data-test="signed-out"
      >
        {{ session.signedOutNotice === 'tooManyAttempts' ? texts.tooManyWrongPasswords : texts.signedOut }}
      </p>
      <label for="password" class="font-medium">{{ texts.passwordLabel }}</label>
      <!-- Asks the browser not to save the password: one a browser fills in without asking who
        is there lets anyone with the device in (docs/devices.md). Browsers may save it anyway. -->
      <input
        id="password"
        v-model="password"
        type="password"
        autocomplete="off"
        autofocus
        class="h-9 rounded-lg border border-line bg-surface px-3 text-fg focus:border-accent"
      />
      <Btn type="submit" variant="primary" :disabled="busy" class="self-start">
        {{ texts.signIn }}
      </Btn>
      <p v-if="error" class="text-error" role="alert" data-test="login-error">{{ error }}</p>
    </form>
  </section>
</template>
