<script setup lang="ts">
// A request the agent waits for an answer to: its title, a plan's full text, and the agent's
// options as buttons; for questions, every question's options (one or several each) and Submit
// once each question has an answer. What happens next comes as events: when another window
// answered first (409 ALREADY_ANSWERED) nothing is shown. Everything is shown as text.
import { computed, reactive, ref } from 'vue'
import { ApiError, answerRequest, type Answer, type Request } from '../api'
import { texts } from '../texts'

const props = defineProps<{ sessionId: string; request: Request }>()

const answering = ref(false)
const message = ref('')
// The options picked per question id.
const picked = reactive<Record<string, string[]>>({})

const questions = computed(() => props.request.questions ?? [])
const complete = computed(() => questions.value.every((q) => (picked[q.id]?.length ?? 0) > 0))

function pick(questionId: string, optionId: string, multi: boolean, on: boolean) {
  const others = (picked[questionId] ?? []).filter((o) => o !== optionId)
  if (!multi) picked[questionId] = on ? [optionId] : []
  else picked[questionId] = on ? [...others, optionId] : others
}

async function send(answer: Answer) {
  if (answering.value) return
  answering.value = true
  message.value = ''
  try {
    await answerRequest(props.sessionId, props.request.requestId, answer)
  } catch (e) {
    if (e instanceof ApiError && e.code !== 'ALREADY_ANSWERED') message.value = e.message
  } finally {
    answering.value = false
  }
}

function submit() {
  if (!complete.value) return
  // In the order the questions and their options were given.
  const answers: Record<string, string[]> = {}
  for (const q of questions.value) {
    const mine = picked[q.id] ?? []
    answers[q.id] = q.options.filter((o) => mine.includes(o.id)).map((o) => o.id)
  }
  void send({ answers })
}

const button = 'rounded border border-slate-300 bg-white px-3 py-1.5 hover:bg-slate-100 disabled:opacity-60'
const primary = 'rounded bg-slate-900 px-4 py-1.5 text-white disabled:opacity-60'
</script>

<template>
  <div
    class="flex flex-col gap-3 rounded-lg border border-amber-300 bg-amber-50 px-4 py-3"
    :data-kind="request.kind"
    data-test="request"
  >
    <p class="font-medium break-words whitespace-pre-wrap" data-test="request-title">
      {{ request.title }}
    </p>
    <pre
      v-if="request.body !== null"
      class="max-h-96 overflow-auto rounded border border-slate-200 bg-white px-3 py-2 text-sm whitespace-pre-wrap"
      data-test="request-body"
      >{{ request.body }}</pre
    >
    <form v-if="questions.length > 0" class="flex flex-col gap-3" @submit.prevent="submit">
      <fieldset v-for="q in questions" :key="q.id" class="flex flex-col gap-1" data-test="question">
        <legend class="mb-1 font-medium break-words" data-test="question-text">{{ q.text }}</legend>
        <label v-for="o in q.options" :key="o.id" class="flex items-center gap-2">
          <input
            :type="q.multi ? 'checkbox' : 'radio'"
            :name="`${request.requestId}-${q.id}`"
            :value="o.id"
            :checked="picked[q.id]?.includes(o.id) ?? false"
            data-test="question-option"
            @change="pick(q.id, o.id, q.multi, ($event.target as HTMLInputElement).checked)"
          />
          <span class="break-words">{{ o.label }}</span>
        </label>
      </fieldset>
      <div>
        <button
          type="submit"
          :class="primary"
          :disabled="!complete || answering"
          data-test="submit-answer"
        >
          {{ texts.submit }}
        </button>
      </div>
    </form>
    <div v-else class="flex flex-wrap gap-2">
      <button
        v-for="o in request.options"
        :key="o.id"
        type="button"
        :class="button"
        :disabled="answering"
        data-test="request-option"
        @click="send({ optionId: o.id })"
      >
        {{ o.label }}
      </button>
    </div>
    <p v-if="message" class="text-red-700" role="alert" data-test="request-error">{{ message }}</p>
  </div>
</template>
