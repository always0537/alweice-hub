<script setup lang="ts">
// A request the agent waits for an answer to, as V1 shows it: its title, a plan's text as
// Markdown, and the agent's options as buttons (the first one stands out); for questions, every
// question's options (one or several each) and Send answers once each question has an answer. A
// question may also take an answer typed in a line of its own, the last of its options; Enter there
// sends nothing. At the bottom of every card is a field for a message instead of an answer (PRD-70):
// sending it refuses the request. Its keys are those of the `Composer`. What is picked and typed is
// kept in `requestDrafts.ts`.
// What happens next comes as events: when another window answered first (409 ALREADY_ANSWERED)
// nothing is shown. With `viewOnly` (another Hub's conversation, PRD-57) it is only read. Only the
// plan goes through Markdown; titles and options are text.
import { computed, ref, watch } from 'vue'
import { ApiError, answerRequest, type Answer, type Question, type Request } from '../../api'
import { requestDraft, takesReplies } from '../../requestDrafts'
import { texts } from '../../texts'
import { touchPrimary } from '../../touch'
import { useMachine } from './machine'
import Btn from '../ui/Btn.vue'
import Markdown from '../ui/Markdown.vue'

const props = defineProps<{ sessionId: string; request: Request; viewOnly?: boolean }>()
const machine = useMachine()

const answering = ref(false)
const message = ref('')
// Read once: a card is only ever of one request.
const draft = requestDraft(`${machine.value}/${props.sessionId}`, props.request.requestId)
for (const q of props.request.questions ?? []) {
  draft.questions[q.id] ??= { picked: [], own: false, text: '' }
}

// Why the last answer was refused is over once it can be given again.
watch(
  () => props.viewOnly,
  (now) => {
    if (!now) message.value = ''
  },
)

const questions = computed(() => props.request.questions ?? [])
const complete = computed(() =>
  questions.value.every((q) => {
    const { picked, own, text } = draft.questions[q.id]!
    return own ? text.trim() !== '' : picked.length > 0
  }),
)
const canReply = computed(() => !props.viewOnly && takesReplies(machine.value))

function pick(q: Question, optionId: string, on: boolean) {
  const mine = draft.questions[q.id]!
  const others = q.multi ? mine.picked.filter((o) => o !== optionId) : []
  mine.picked = on ? [...others, optionId] : others
  if (!q.multi) mine.own = false
}

function pickOwn(q: Question, on = true) {
  const mine = draft.questions[q.id]!
  mine.own = on
  if (!q.multi) mine.picked = []
}

const isPicked = (questionId: string, optionId: string) =>
  draft.questions[questionId]!.picked.includes(optionId)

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
  const own: Record<string, string> = {}
  for (const q of questions.value) {
    const mine = draft.questions[q.id]!
    answers[q.id] = q.options.filter((o) => mine.picked.includes(o.id)).map((o) => o.id)
    if (mine.own) own[q.id] = mine.text
  }
  void send(Object.keys(own).length > 0 ? { answers, own } : { answers })
}

function sendReply() {
  if (draft.reply.trim() !== '') void send({ reply: draft.reply })
}

// Read once: the device does not change while the card is shown.
const onTouch = touchPrimary()

function onReplyKey(e: KeyboardEvent) {
  if (e.key !== 'Enter' || e.shiftKey || e.isComposing || onTouch) return
  e.preventDefault()
  sendReply()
}

const title = 'text-[14.5px] font-semibold break-words whitespace-pre-wrap text-fg'
const option = (on: boolean) => [
  'flex items-center gap-2.5 rounded-lg border bg-surface px-3 py-2',
  props.viewOnly ? '' : 'cursor-pointer transition-colors duration-100 hover:bg-surface-hover',
  on ? 'border-waiting shadow-[0_0_0_1px_var(--waiting)]' : 'border-line',
]
const typing = 'min-w-0 text-fg outline-none placeholder:text-faint'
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
              @change="pick(q, o.id, ($event.target as HTMLInputElement).checked)"
            />
            <span class="min-w-0 font-medium break-words text-fg">{{ o.label }}</span>
          </label>
          <div v-if="q.own && !viewOnly" :class="option(draft.questions[q.id]!.own)">
            <input
              :type="q.multi ? 'checkbox' : 'radio'"
              :name="`${request.requestId}-${q.id}`"
              :checked="draft.questions[q.id]!.own"
              :aria-label="texts.ownAnswer"
              class="shrink-0 accent-waiting"
              data-test="question-own"
              @change="pickOwn(q, ($event.target as HTMLInputElement).checked)"
            />
            <input
              v-model="draft.questions[q.id]!.text"
              type="text"
              autocomplete="off"
              :aria-label="texts.ownAnswer"
              :placeholder="texts.ownAnswer"
              :class="[typing, 'w-full flex-1 bg-transparent']"
              data-test="question-own-text"
              @click="pickOwn(q)"
              @input="pickOwn(q)"
              @keydown.enter.prevent
            />
          </div>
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
    <div v-if="canReply" class="flex min-w-0 flex-col gap-2">
      <textarea
        v-model="draft.reply"
        rows="2"
        :aria-label="texts.replyToRequest"
        :placeholder="texts.replyToRequest"
        :class="[
          typing,
          'scroll-thin block max-h-[160px] w-full resize-none overflow-y-auto rounded-lg border border-line bg-surface px-3 py-2 text-[14px] leading-[1.6] focus:border-line-strong',
        ]"
        data-test="reply-text"
        @keydown="onReplyKey"
      />
      <div class="flex flex-wrap items-center gap-x-3 gap-y-2">
        <Btn
          :disabled="draft.reply.trim() === '' || answering"
          data-test="send-reply"
          @click="sendReply"
        >
          {{ texts.sendReply }}
        </Btn>
        <span class="min-w-0 flex-[1_1_180px] text-[12.5px] text-muted" data-test="reply-hint">{{
          texts.replyHint
        }}</span>
      </div>
    </div>
    <p v-if="message" class="text-[13px] text-error" role="alert" data-test="request-error">
      {{ message }}
    </p>
  </section>
</template>
