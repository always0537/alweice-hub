<script setup lang="ts">
import type { Mail } from '../../api'
import { showsMailText } from './mail'
import MailSource from './MailSource.vue'

defineProps<{ mail: Mail; searched?: boolean; queued?: boolean }>()
</script>

<template>
  <div
    class="my-1 flex max-w-[80%] flex-col items-start gap-1 self-start part-narrow:max-w-[92%]"
    data-test="note"
  >
    <MailSource :mail="mail" :searched="searched" />
    <p
      v-if="showsMailText(mail, mail.text)"
      class="max-w-full rounded-xl border bg-surface px-3.5 py-2.5 text-[14px] leading-[1.6] break-words whitespace-pre-wrap"
      :class="queued ? 'border-dashed border-line-strong text-fg-2' : 'border-line text-fg'"
      data-test="note-text"
      :data-find="searched ? '' : undefined"
      v-text="mail.text"
    />
  </div>
</template>
