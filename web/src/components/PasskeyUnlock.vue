<script setup lang="ts">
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
