<script setup lang="ts">
// A request the agent waits for an answer to, as V1 shows it: its title, a plan's text as
// Markdown, and the agent's options as buttons (the first one stands out); for questions, every
// question's options (one or several each) and Send answers once each question has an answer.
// What happens next comes as events: when another window answered first (409 ALREADY_ANSWERED)
// nothing is shown. With `viewOnly` (another Hub's conversation, PRD-57) it is only read. Only the
// plan goes through Markdown; titles and options are text.
import { computed, reactive, ref, watch } from 'vue'
import { ApiError, answerRequest, type Answer, type Request } from '../../api'
import { useMachine } from './machine'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'
import Markdown from '../ui/Markdown.vue'

const props = defineProps<{ sessionId: string; request: Request; viewOnly?: boolean }>()
const machine = useMachine()

const answering = ref(false)
const message = ref('')
// The options picked per question id.
const picked = reactive<Record<string, string[]>>({})

// Why the last answer was refused is over once it can be given again.
watch(
  () => props.viewOnly,
  (now) => {
    if (!now) message.value = ''
  },
)

const questions = computed(() => props.request.questions ?? [])
const complete = computed(() => questions.value.every((q) => (picked[q.id]?.length ?? 0) > 0))

function pick(questionId: string, optionId: string, multi: boolean, on: boolean) {
  const others = (picked[questionId] ?? []).filter((o) => o !== optionId)
  if (!multi) picked[questionId] = on ? [optionId] : []
  else picked[questionId] = on ? [...others, optionId] : others
}

const isPicked = (questionId: string, optionId: string) =>
  picked[questionId]?.includes(optionId) ?? false

async function send(answer: Answer) {
  if (answering.value) return
  answering.value = true
  message.value = ''
  try {
    await answerRequest(props.sessionId, props.request.requestId, answer, machine.value)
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

const title = 'text-[14.5px] font-semibold break-words whitespace-pre-wrap text-fg'
const option = (on: boolean) => [
  'flex items-center gap-2.5 rounded-lg border bg-surface px-3 py-2',
  props.viewOnly ? '' : 'cursor-pointer transition-colors duration-100 hover:bg-surface-hover',
  on ? 'border-waiting shadow-[0_0_0_1px_var(--waiting)]' : 'border-line',
]
</script>

<template>
  <section
    class="flex flex-col gap-3 rounded-xl border border-waiting-border bg-waiting-tint px-4 py-3.5 shadow-sm"
    :aria-label="texts.needsYou"
    :data-kind="request.kind"
    data-test="request"
  >
    <h3 :class="title" data-test="request-title">{{ request.title }}</h3>
    <div
      v-if="request.body !== null"
      class="scroll-thin max-h-[260px] overflow-y-auto rounded-sm border border-line bg-surface px-3.5 py-2.5 text-sm text-fg"
      data-test="request-body"
    >
      <Markdown :text="request.body" />
    </div>
    <form v-if="questions.length > 0" class="flex flex-col gap-4" @submit.prevent="submit">
      <fieldset
        v-for="q in questions"
        :key="q.id"
        class="m-0 min-w-0 border-0 p-0"
        data-test="question"
      >
        <legend :class="['mb-2.5', title]" data-test="question-text">{{ q.text }}</legend>
        <div class="grid gap-1.5">
          <label v-for="o in q.options" :key="o.id" :class="option(isPicked(q.id, o.id))">
            <input
              :type="q.multi ? 'checkbox' : 'radio'"
              :name="`${request.requestId}-${q.id}`"
              :value="o.id"
              :checked="isPicked(q.id, o.id)"
              :disabled="viewOnly"
              class="accent-waiting"
              data-test="question-option"
              @change="pick(q.id, o.id, q.multi, ($event.target as HTMLInputElement).checked)"
            />
            <span class="min-w-0 font-medium break-words text-fg">{{ o.label }}</span>
          </label>
        </div>
      </fieldset>
      <div v-if="!viewOnly" class="flex flex-wrap gap-2">
        <Btn
          type="submit"
          variant="waiting"
          :disabled="!complete || answering"
          data-test="submit-answer"
        >
          {{ texts.sendAnswers }}
        </Btn>
      </div>
    </form>
    <div v-else class="flex flex-wrap gap-2">
      <Btn
        v-for="(o, i) in request.options"
        :key="o.id"
        :variant="i === 0 ? 'waiting' : 'default'"
        :disabled="answering || viewOnly"
        data-test="request-option"
        @click="send({ optionId: o.id })"
      >
        {{ o.label }}
      </Btn>
    </div>
    <p v-if="message" class="text-[13px] text-error" role="alert" data-test="request-error">
      {{ message }}
    </p>
  </section>
</template>
