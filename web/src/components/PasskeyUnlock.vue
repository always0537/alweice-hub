<script setup lang="ts">
// The lock screen's Unlock with fingerprint (PRD-27, I8), in LockScreen's `passkey` slot: a
// challenge from the core, the browser's window, the answer back to the core, then `unlocked()`.
// The browser's window cancelled or failed says so through `fail`, as does any error of the core
// (its own words). A core that can't be reached shows nothing here: the lock screen's own reading
// says so ("Can't reach the Hub. Retrying…"). A failure never counts as a wrong password.
import { ref } from 'vue'
import { ApiError, unlockOptions, unlockWithPasskey } from '../api'
import { session } from '../session'
import { texts } from '../texts'
import { getAssertion } from '../webauthn'
import Btn from './ui/Btn.vue'

const { unlocked, fail } = defineProps<{
  unlocked: () => Promise<void>
  fail: (message: string) => void
}>()

const busy = ref(false)

async function unlock() {
  if (busy.value) return
  busy.value = true
  try {
    const options = await unlockOptions()
    let body
    try {
      body = await getAssertion(options)
    } catch {
      fail(texts.passkeyCheckFailed)
      return
    }
    await unlockWithPasskey(body)
    await unlocked()
  } catch (e) {
    // Signed out meanwhile: the app is on /login, saying why.
    if (e instanceof ApiError && session.signedIn) fail(e.message)
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <Btn variant="primary" :disabled="busy" data-test="lock-passkey" @click="unlock">
    {{ texts.unlock }}
  </Btn>
</template>
