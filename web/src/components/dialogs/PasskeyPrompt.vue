<script setup lang="ts">
// Asked once, right after signing in on a device that can use fingerprint unlock and has none
// (PRD-27 decision 9): Set up runs the browser's window and saves the passkey; Not now (or closing)
// does not ask again, This device of Settings can set it up later. Within a minute of signing in no
// password is needed; after that the core asks for it (`PASSWORD_REQUIRED`) and the dialog turns
// into a password field.
import { nextTick, ref, useTemplateRef } from 'vue'
import { setUpPasskey } from '../../passkeySetup'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'
import Modal from '../ui/Modal.vue'

const emit = defineEmits<{ close: [] }>()

const needsPassword = ref(false)
const password = ref('')
const error = ref('')
const busy = ref(false)
const input = useTemplateRef<HTMLInputElement>('input')

async function setUp() {
  if (busy.value) return
  busy.value = true
  error.value = ''
  try {
    const outcome = await setUpPasskey(needsPassword.value ? password.value : undefined)
    switch (outcome.kind) {
      case 'done':
        emit('close')
        return
      case 'needsPassword':
        needsPassword.value = true
        await nextTick()
        input.value?.focus()
        return
      case 'failed':
        error.value = outcome.message
        if (outcome.code === 'WRONG_PASSWORD') password.value = ''
        return
      case 'handled':
        return
    }
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <Modal
    :title="needsPassword ? texts.passkeyPasswordTitle : texts.passkeyPromptTitle"
    @close="emit('close')"
  >
    <form
      v-if="needsPassword"
      id="passkey-prompt-form"
      class="flex flex-col gap-2"
      @submit.prevent="setUp"
    >
      <label for="passkey-prompt-password" class="text-[13px] font-medium">
        {{ texts.passwordLabel }}
      </label>
      <!-- Not saved by the browser, as on the sign-in page. -->
      <input
        id="passkey-prompt-password"
        ref="input"
        v-model="password"
        type="password"
        autocomplete="off"
        class="h-9 rounded-lg border border-line bg-bg px-3 text-fg focus:border-accent focus:outline-none"
        data-test="passkey-prompt-password"
      />
    </form>
    <p class="min-h-[1.5em] text-[13px] text-error" role="alert" data-test="passkey-prompt-error">
      {{ error }}
    </p>
    <template #footer>
      <Btn variant="quiet" data-test="passkey-not-now" @click="emit('close')">
        {{ texts.passkeyNotNow }}
      </Btn>
      <Btn
        v-if="needsPassword"
        type="submit"
        form="passkey-prompt-form"
        variant="primary"
        :disabled="busy"
        data-test="passkey-set-up"
      >
        {{ texts.passkeySetUp }}
      </Btn>
      <Btn v-else variant="primary" :disabled="busy" data-test="passkey-set-up" @click="setUp">
        {{ texts.passkeySetUp }}
      </Btn>
    </template>
  </Modal>
</template>
