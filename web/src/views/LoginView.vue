<script setup lang="ts">
import { ref } from 'vue'
import { useRouter } from 'vue-router'
import { ApiError, login } from '../api'
import { session } from '../session'
import { loadState } from '../state'
import { texts } from '../texts'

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
    session.signedOutNotice = false
    await loadState(true)
    if (session.signedIn) await router.replace('/agents')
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
        class="rounded bg-amber-50 px-3 py-2 text-amber-900"
        data-test="signed-out"
      >
        {{ texts.signedOut }}
      </p>
      <label for="password" class="font-medium">{{ texts.passwordLabel }}</label>
      <input
        id="password"
        v-model="password"
        type="password"
        autocomplete="current-password"
        autofocus
        class="rounded border border-slate-300 px-3 py-2"
      />
      <button
        type="submit"
        :disabled="busy"
        class="self-start rounded bg-slate-900 px-4 py-2 text-white disabled:opacity-60"
      >
        {{ texts.signIn }}
      </button>
      <p v-if="error" class="text-red-700" role="alert" data-test="login-error">{{ error }}</p>
    </form>
  </section>
</template>
