<script setup lang="ts">
// The steps of signing in to one agent's account, in its row of Agent settings (PRD-45): what to
// do now, the sign-in page's link, the code to enter there or the field for the one it gives, and
// how it ended. What was typed stays here while the step changes under it. Agent settings decides
// when focus moves, as it also goes to and from the row's Sign in.
import { computed, nextTick, ref, useTemplateRef, watch } from 'vue'
import type { MachineId } from '../../api'
import { cancelSignIn, startSignIn, submitCode, type SignInView } from '../../signIns'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'
import CopyBtn from '../ui/CopyBtn.vue'

const props = defineProps<{ machine: MachineId; agentId: string; view: SignInView }>()

const text = computed(() => {
  const { state, reason } = props.view
  switch (state) {
    case 'starting':
      return texts.signInStarting
    case 'paste_code':
      return texts.signInPaste
    case 'enter_code':
      return texts.signInEnter
    case 'checking':
      return texts.signInChecking
    case 'succeeded':
      return texts.signInDone
    case 'timed_out':
      return texts.signInTimedOut
    case 'failed':
      return texts.signInFailed(texts.signInReason[reason ?? 'stopped'])
  }
})
const failed = computed(() => props.view.state === 'failed' || props.view.state === 'timed_out')
const color = computed(() =>
  failed.value ? 'text-error' : props.view.state === 'succeeded' ? 'text-idle' : 'text-fg',
)

const block = useTemplateRef<HTMLElement>('block')
const field = useTemplateRef<HTMLInputElement>('field')
const retry = useTemplateRef<InstanceType<typeof Btn>>('retry')

const hasFocus = () => block.value?.contains(document.activeElement) ?? false

function focusOn(what: 'block' | 'field' | 'retry') {
  const el = { block, field, retry }[what].value
  ;(el instanceof HTMLElement ? el : (el?.$el as HTMLElement | undefined))?.focus()
}

defineExpose({ hasFocus, focusOn })

const code = ref('')
let sending = false

watch(
  () => props.view.state,
  (state) => {
    if (state !== 'paste_code') code.value = ''
  },
)

async function send() {
  if (sending || code.value.trim() === '') return
  sending = true
  const result = await submitCode(props.machine, props.agentId, code.value)
  sending = false
  if (result === 'unanswered') return
  // Before the field is emptied: Continue is then disabled, and a browser takes focus off it.
  const held = hasFocus()
  code.value = ''
  if (!held) return
  await nextTick()
  focusOn(result === 'refused' ? 'field' : 'block')
}
</script>

<template>
  <div
    ref="block"
    tabindex="-1"
    role="group"
    :aria-label="texts.signIn"
    class="flex min-w-0 flex-col items-start gap-2 rounded-lg border border-line bg-sunken px-3 py-2.5 focus:outline-none"
    data-test="sign-in-steps"
  >
    <p role="status" class="text-[13px]" :class="color" data-test="sign-in-text">{{ text }}</p>
    <p
      v-if="view.state === 'enter_code'"
      class="font-mono text-lg font-semibold tracking-wider break-all select-all"
      data-test="sign-in-code"
    >
      {{ view.code }}
    </p>
    <div v-if="view.url" class="flex flex-wrap items-center gap-2">
      <a
        :href="view.url"
        target="_blank"
        rel="noopener noreferrer"
        class="inline-flex h-[30px] items-center rounded-lg border border-accent bg-accent px-2.5 text-[13px] font-medium whitespace-nowrap text-accent-ink hover:bg-accent-hover"
        data-test="sign-in-link"
        >{{ texts.openSignInPage }}</a
      >
      <CopyBtn
        v-if="view.state === 'enter_code'"
        :text="view.code ?? ''"
        :label="texts.copyCode"
        :caption="texts.copyCode"
      />
      <CopyBtn v-else :text="view.url" :label="texts.copyLink" :caption="texts.copyLink" />
    </div>
    <form
      v-if="view.state === 'paste_code'"
      class="flex w-full min-w-0 flex-col gap-1"
      @submit.prevent="send"
    >
      <div class="flex min-w-0 items-center gap-2">
        <input
          ref="field"
          v-model="code"
          type="text"
          class="h-8 w-full min-w-0 flex-1 rounded-lg border border-line bg-bg px-2.5 font-mono text-[13px] text-fg placeholder:text-faint focus:border-accent focus:outline-none"
          :aria-label="texts.pasteCode"
          :placeholder="texts.pasteCode"
          autocomplete="off"
          autocapitalize="off"
          autocorrect="off"
          spellcheck="false"
          data-test="sign-in-field"
        />
        <Btn type="submit" size="sm" variant="primary" :disabled="code.trim() === ''">
          {{ texts.continue }}
        </Btn>
      </div>
      <p v-if="view.incomplete" class="text-xs text-error" role="alert" data-test="sign-in-incomplete">
        {{ texts.signInIncomplete }}
      </p>
    </form>
    <Btn v-if="failed" ref="retry" size="sm" @click="startSignIn(machine, agentId)">
      {{ texts.tryAgain }}
    </Btn>
    <Btn
      v-else-if="view.state !== 'succeeded'"
      size="sm"
      variant="quiet"
      @click="cancelSignIn(machine, agentId)"
    >
      {{ texts.cancel }}
    </Btn>
  </div>
</template>
