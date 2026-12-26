<script setup lang="ts">
// Setting up fingerprint unlock for this device (PRD-27), always with the password first (decision
// 6), or why it can't be used at this address; whether the device has a fingerprint reader or a PIN
// is the browser's business (decision 25), so nothing asks it beforehand. Messages from the core are
// shown as it wrote them.
import { computed, nextTick, ref, useTemplateRef } from 'vue'
import { lockState } from '../../lock'
import { setUpPasskey } from '../../passkeySetup'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'

const emit = defineEmits<{ done: [] }>()

/** Why fingerprint unlock can't be set up at this address; `null` when it can. */
const passkeyWhyNot = computed(() => {
  switch (lockState.device?.passkeyAvailable) {
    case 'needs_https':
      return texts.passkeyNeedsHttps
    case 'use_localhost':
      return texts.passkeyUseLocalhost(location.port)
    case 'needs_hostname':
      return texts.passkeyNeedsHostname
    default:
      return null
  }
})

const settingUp = ref(false)
const setupPassword = ref('')
const setupError = ref('')
const setupBusy = ref(false)
const setupInput = useTemplateRef<HTMLInputElement>('setupInput')

async function startSetup() {
  settingUp.value = true
  setupPassword.value = ''
  setupError.value = ''
  await nextTick()
  setupInput.value?.focus()
}

async function submitSetup() {
  if (setupBusy.value) return
  setupBusy.value = true
  setupError.value = ''
  try {
    const outcome = await setUpPasskey(setupPassword.value)
    if (outcome.kind === 'done') {
      settingUp.value = false
      setupPassword.value = ''
      emit('done')
    } else if (outcome.kind === 'failed') {
      setupError.value = outcome.message
      if (outcome.code === 'WRONG_PASSWORD') setupPassword.value = ''
    }
  } finally {
    setupBusy.value = false
  }
}

const input =
  'h-8 w-full min-w-0 rounded-lg border border-line bg-bg px-2.5 text-[13px] text-fg focus:border-accent focus:outline-none'
</script>

<template>
  <p v-if="passkeyWhyNot" class="text-xs text-fg-2" data-test="device-passkey-why">
    {{ passkeyWhyNot }}
  </p>
  <form
    v-else-if="settingUp"
    class="flex w-full flex-col gap-1.5 rounded-lg border border-line bg-sunken px-3 py-2.5"
    data-test="device-passkey-form"
    @submit.prevent="submitSetup"
  >
    <p class="text-[13px] font-medium" data-test="device-passkey-title">
      {{ texts.passkeyPasswordTitle }}
    </p>
    <label for="device-passkey-password" class="text-xs font-medium text-muted">
      {{ texts.passwordLabel }}
    </label>
    <!-- Not saved by the browser, as on the sign-in page. -->
    <input
      id="device-passkey-password"
      ref="setupInput"
      v-model="setupPassword"
      type="password"
      autocomplete="off"
      :class="input"
      data-test="device-passkey-password"
      @keydown.esc.stop.prevent="settingUp = false"
    />
    <p
      v-if="setupError"
      class="text-xs text-error"
      role="alert"
      data-test="device-passkey-error"
    >
      {{ setupError }}
    </p>
    <div class="flex justify-end gap-2">
      <Btn size="sm" variant="quiet" @click="settingUp = false">{{ texts.cancel }}</Btn>
      <Btn
        type="submit"
        size="sm"
        variant="primary"
        :disabled="setupBusy"
        data-test="device-passkey-submit"
      >
        {{ texts.passkeySetUp }}
      </Btn>
    </div>
  </form>
  <Btn v-else size="sm" data-test="device-set-up" @click="startSetup">
    {{ texts.setUpFingerprint }}
  </Btn>
</template>
