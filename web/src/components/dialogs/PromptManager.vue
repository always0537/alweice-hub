<script setup lang="ts">
// The system prompts of one machine's agents (PRD-65), a tab for each: read or edited, and saved only
// when asked to, as a conversation that starts meanwhile would read half of a change. What is typed
// is kept by prompts.ts, so leaving this page loses nothing.
import {
  computed,
  nextTick,
  onBeforeUnmount,
  onMounted,
  reactive,
  ref,
  useId,
  useTemplateRef,
  watch,
} from 'vue'
import type { MachineId } from '../../api'
import { baseName, parentOf } from '../../files/path'
import { useKeptFocus } from '../../keptFocus'
import type { Spot } from '../../promptPlace'
import { fullOf, usePrompts } from '../../prompts'
import { texts } from '../../texts'
import { ui } from '../../ui'
import Btn from '../ui/Btn.vue'
import PromptEditor from './PromptEditor.vue'
import PromptReader from './PromptReader.vue'

const { machine } = defineProps<{
  machine: MachineId
  /** Where the buttons go that are about how the text is seen. */
  actions: HTMLElement
}>()

const rootEl = useTemplateRef<HTMLElement>('root')
useKeptFocus(rootEl)

const prompts = usePrompts(machine)

// --- Which agent ---

const picked = ref<string | null>(null)
const item = computed(
  () => prompts.list.find(({ id }) => id === picked.value) ?? prompts.list[0] ?? null,
)
const current = computed(() => item.value?.id ?? null)
const canUse = computed(() => item.value?.state === 'ok')
const nameOf = (id: string) => prompts.list.find((other) => other.id === id)?.name ?? id

const id = useId()
const tabId = (agent: string) => `${id}-tab-${agent}`
const tabEls = useTemplateRef<HTMLElement[]>('tabs')

function onTabKey(e: KeyboardEvent) {
  // Alt and an arrow is the browser's own Back.
  if (e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return
  const { list } = prompts
  const at = list.findIndex((other) => other.id === current.value)
  const to = {
    ArrowLeft: (at - 1 + list.length) % list.length,
    ArrowRight: (at + 1) % list.length,
    Home: 0,
    End: list.length - 1,
  }[e.key]
  const next = to === undefined ? undefined : list[to]
  if (!next) return
  e.preventDefault()
  picked.value = next.id
  tabEls.value?.find((el) => el.id === tabId(next.id))?.focus({ preventScroll: true })
}

// --- How it is seen ---

type View = 'read' | 'edit'
/** By agent, from when each is first shown. */
const views = reactive(new Map<string, View>())
const view = computed<View>(() => (current.value && views.get(current.value)) || 'read')
watch(
  () => canUse.value && !views.has(current.value!),
  (isNew) => {
    if (isNew) views.set(current.value!, item.value!.text === '' ? 'edit' : 'read')
  },
  { immediate: true, flush: 'sync' },
)

const spots = new Map<string, Spot>()
function spotOf(agent: string): Spot {
  let spot = spots.get(agent)
  if (!spot) spots.set(agent, (spot = { place: null }))
  return spot
}

const editorEl = useTemplateRef<InstanceType<typeof PromptEditor>>('editor')
/** Made when it is first needed, then kept: it has what can be undone. */
const hasEditor = ref(false)
watch(
  () => canUse.value && view.value === 'edit',
  (isEditing) => {
    if (isEditing) hasEditor.value = true
  },
  { immediate: true },
)

async function see(next: View) {
  if (view.value === next) return
  views.set(current.value!, next)
  if (next === 'read') return
  // Once it is made and shown.
  await nextTick()
  await nextTick()
  editorEl.value?.focus()
}

// --- What is done with it ---

interface Part {
  text: string
  tone: 'ok' | 'error' | 'plain'
}
/** What the last thing done came to; gone once the text or the agent is another. */
const result = ref<Part[]>([])

function onEdit(text: string) {
  prompts.edit(current.value!, text)
  result.value = []
}
watch(current, () => (result.value = []), { flush: 'sync' })

const isIdle = computed(() => prompts.busy === null)
const canSave = computed(
  () =>
    canUse.value && isIdle.value && item.value!.dirty && !item.value!.changedOutside,
)

// The browser takes the focus from a button that can no longer be pressed, some time later.
watch(
  () => [prompts.busy, canSave.value],
  () => {
    const el = document.activeElement
    if (el instanceof HTMLButtonElement && el.disabled && rootEl.value?.contains(el)) {
      rootEl.value.focus({ preventScroll: true })
    }
  },
  { flush: 'post' },
)

async function saveWith(how: 'save' | 'keepMine') {
  const agent = current.value!
  result.value = []
  const why = await prompts[how](agent)
  if (current.value !== agent) return
  if (why !== null) {
    result.value = [{ text: texts.promptNotSavedWhy(why), tone: 'error' }]
  } else if (!item.value!.dirty) {
    result.value = [
      { text: texts.promptSaved, tone: 'ok' },
      { text: texts.promptUsedNext, tone: 'plain' },
    ]
  }
}

function undo() {
  prompts.revert(current.value!)
  result.value = []
}

function loadTheirs() {
  prompts.loadTheirs(current.value!)
  result.value = []
}

const status = computed<Part[]>(() => {
  if (prompts.busy === 'saving') return [{ text: texts.promptSaving, tone: 'plain' }]
  // The notice above says it.
  if (item.value?.changedOutside) return []
  if (result.value.length > 0) return result.value
  return item.value?.dirty ? [{ text: texts.promptNotSaved, tone: 'plain' }] : []
})
const TONES = { ok: 'text-add-ink', error: 'text-error', plain: '' }

function onKeydown(e: KeyboardEvent) {
  if (!(e.ctrlKey || e.metaKey) || e.altKey || e.shiftKey || e.key.toLowerCase() !== 's') return
  // Also when there is nothing to save: the browser would offer to save the page.
  e.preventDefault()
  if (canSave.value) void saveWith('save')
}
onMounted(() => window.addEventListener('keydown', onKeydown))
onBeforeUnmount(() => window.removeEventListener('keydown', onKeydown))

// --- What there is to say about it ---

const bytesOf = (text: string | null) => new TextEncoder().encode(text ?? '').length

const notices = computed(() => {
  const about = item.value
  if (about?.state !== 'ok') return []
  const { name, maxBytes, instead, overrides, sharedWith } = about
  const said = []
  if (maxBytes !== null && bytesOf(fullOf(about)) > maxBytes) {
    said.push(texts.promptTooLong(name, maxBytes))
  }
  if (overrides && instead !== null) {
    said.push(texts.promptOverridden(name, baseName(machine, instead)))
  }
  if (sharedWith.length > 0) said.push(texts.promptShared(sharedWith.map(nameOf)))
  return said
})

/** Why there is nothing to read or edit. */
const whyNot = computed(() => {
  const about = item.value
  if (!about || about.state === 'ok') return null
  if (about.state === 'unreadable') return texts.promptUnreadable(about.error ?? '')
  return texts.promptFolderMissing(parentOf(machine, about.path) ?? about.path)
})

const VIEWS: { id: View; label: string }[] = [
  { id: 'read', label: texts.readPrompt },
  { id: 'edit', label: texts.editPrompt },
]
const box = 'rounded-lg border border-waiting-border bg-waiting-tint px-3 py-2 text-waiting-ink'
</script>

<template>
  <div
    ref="root"
    tabindex="-1"
    class="flex min-h-0 min-w-0 flex-1 flex-col gap-[9px] text-[13px] outline-none"
    data-test="prompt-manager"
  >
    <Teleport :to="actions">
      <div
        v-if="canUse"
        role="group"
        :aria-label="texts.promptView"
        class="inline-flex gap-0.5 rounded-lg border border-line bg-sunken p-0.5"
      >
        <button
          v-for="{ id: to, label } in VIEWS"
          :key="to"
          type="button"
          class="h-7 min-w-[54px] rounded-md px-2 text-[13px]"
          :class="
            view === to
              ? 'bg-surface-hover font-semibold text-fg ring-1 ring-line-strong'
              : 'text-muted hover:text-fg'
          "
          :aria-pressed="view === to"
          :data-test="`prompt-view-${to}`"
          @click="see(to)"
        >
          {{ label }}
        </button>
      </div>
    </Teleport>

    <p v-if="prompts.loading" class="text-muted" data-test="prompts-loading">{{ texts.loading }}</p>
    <div
      v-else-if="prompts.loadError !== null"
      class="flex flex-col items-start gap-2"
      role="alert"
    >
      <p class="break-words text-error" data-test="prompts-error">
        {{ texts.promptsUnreadable(prompts.loadError) }}
      </p>
      <Btn size="sm" data-test="prompts-retry" @click="prompts.retry()">{{ texts.tryAgain }}</Btn>
    </div>
    <div v-else-if="item === null" class="flex flex-col items-start gap-2">
      <p class="text-muted" data-test="no-prompts">{{ texts.noAgentsHere }}</p>
      <Btn size="sm" data-test="prompts-open-agents" @click="ui.section = 'agents'">
        {{ texts.openAgents }}
      </Btn>
    </div>
    <template v-else>
      <div
        role="tablist"
        :aria-label="texts.agents"
        class="grid shrink-0 grid-cols-[repeat(auto-fit,minmax(66px,1fr))] gap-0.5 rounded-[9px] border border-line bg-sunken p-0.5"
        @keydown="onTabKey"
      >
        <button
          v-for="agent in prompts.list"
          :id="tabId(agent.id)"
          :key="agent.id"
          ref="tabs"
          type="button"
          role="tab"
          class="inline-flex h-8 min-w-0 items-center justify-center gap-1 rounded-[7px] px-1.5 text-[13.5px]"
          :class="
            agent.id === current
              ? 'bg-surface-hover font-semibold text-fg ring-1 ring-line-strong'
              : 'text-muted hover:text-fg'
          "
          :title="agent.name"
          :aria-selected="agent.id === current"
          :aria-controls="`${id}-panel`"
          :tabindex="agent.id === current ? 0 : -1"
          data-test="prompt-tab"
          @click="picked = agent.id"
        >
          <span class="truncate">{{ agent.name }}</span>
          <span v-if="agent.dirty" class="shrink-0" data-test="prompt-dirty">
            <span aria-hidden="true">•</span>
            <span class="sr-only">{{ texts.promptNotSaved }}</span>
          </span>
        </button>
      </div>
      <div
        :id="`${id}-panel`"
        role="tabpanel"
        :aria-labelledby="tabId(item.id)"
        class="flex min-h-0 min-w-0 flex-1 flex-col gap-[9px]"
      >
        <p class="-my-[3px] flex shrink-0 gap-2 px-0.5 text-muted" data-test="prompt-path">
          <span class="truncate" :title="item.path">{{ item.path }}</span>
          <span v-if="item.linkTo" class="truncate" :title="item.linkTo">
            {{ texts.promptLinkTo(item.linkTo) }}
          </span>
        </p>
        <div
          v-if="notices.length > 0"
          class="flex shrink-0 flex-col gap-1 break-words"
          :class="box"
          data-test="prompt-notice"
        >
          <p v-for="notice in notices" :key="notice">{{ notice }}</p>
        </div>
        <div
          v-if="item.changedOutside"
          class="flex shrink-0 flex-wrap items-center gap-2"
          :class="box"
          role="alert"
          data-test="prompt-changed"
        >
          <p class="min-w-0 flex-[1_1_220px]">{{ texts.promptChangedOutside }}</p>
          <Btn size="sm" :disabled="!isIdle" data-test="prompt-load-theirs" @click="loadTheirs">
            {{ texts.loadTheirPrompt }}
          </Btn>
          <Btn
            size="sm"
            :disabled="!isIdle"
            data-test="prompt-keep-mine"
            @click="saveWith('keepMine')"
          >
            {{ texts.saveMyPrompt }}
          </Btn>
        </div>

        <p
          v-if="whyNot !== null"
          class="min-h-0 flex-1 overflow-y-auto break-words text-error"
          data-test="prompt-unreadable"
        >
          {{ whyNot }}
        </p>
        <PromptReader
          v-else-if="view === 'read'"
          :key="item.id"
          :text="item.text"
          :label="texts.systemPromptOf(item.name)"
          :empty="texts.noPrompt(item.name)"
          :spot="spotOf(item.id)"
        />
        <PromptEditor
          v-if="hasEditor"
          v-show="canUse && view === 'edit'"
          :id="item.id"
          ref="editor"
          :text="item.text"
          :label="texts.systemPromptOf(item.name)"
          :empty="texts.writePrompt(item.name)"
          :spot="spotOf(item.id)"
          :active="canUse && view === 'edit'"
          @edit="onEdit"
        />

        <div class="flex shrink-0 flex-wrap items-center justify-end gap-2">
          <p
            class="min-w-0 flex-[1_1_60px] leading-[1.3] text-muted [overflow-wrap:anywhere]"
            role="status"
            data-test="prompt-status"
          >
            <template v-for="({ text, tone }, i) in status" :key="i">
              {{ i > 0 ? ' ' : '' }}<span :class="TONES[tone]">{{ text }}</span>
            </template>
          </p>
          <template v-if="canUse">
            <Btn
              v-if="item.dirty && !item.changedOutside"
              :disabled="!isIdle"
              data-test="prompt-undo"
              @click="undo"
            >
              {{ texts.undo }}
            </Btn>
            <Btn
              variant="primary"
              :disabled="!canSave"
              data-test="prompt-save"
              @click="saveWith('save')"
            >
              {{ texts.save }}
            </Btn>
          </template>
        </div>
      </div>
    </template>
  </div>
</template>
