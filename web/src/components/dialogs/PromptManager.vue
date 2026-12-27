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
  shallowRef,
  useId,
  useTemplateRef,
  watch,
} from 'vue'
import type { MachineId } from '../../api'
import { bytesOf } from '../../files/api'
import { baseName, parentOf } from '../../files/path'
import { useKeptFocus } from '../../keptFocus'
import type { Spot } from '../../promptPlace'
import {
  type CopyRecord,
  fullOf,
  leftToUndo,
  type PromptItem,
  usePrompts,
} from '../../prompts'
import { texts } from '../../texts'
import { ui } from '../../ui'
import Btn from '../ui/Btn.vue'
import Icon from '../ui/Icon.vue'
import PromptCopyList, { type CopyTarget } from './PromptCopyList.vue'
import PromptEditor from './PromptEditor.vue'
import PromptReader from './PromptReader.vue'

const { machine } = defineProps<{
  machine: MachineId
  /** Where the buttons go that are about how the text is seen. */
  actions: HTMLElement
}>()
/** Whether the page is enlarged: then only one agent is there, and no tabs. */
const big = defineModel<boolean>('big', { required: true })
const agentName = defineModel<string | null>('agent', { required: true })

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
watch(
  () => item.value?.name ?? null,
  (name) => {
    agentName.value = name
    if (name === null) big.value = false
  },
  { immediate: true },
)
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
  closeList()
  if (view.value === next) return
  views.set(current.value!, next)
  if (next === 'read') return
  // Once it is made and shown.
  await nextTick()
  await nextTick()
  editorEl.value?.focus()
}

function resize() {
  closeList()
  big.value = !big.value
}

// --- What is done with it ---

interface Part {
  text: string
  tone: 'ok' | 'error' | 'plain'
}
/** What the last thing done came to; gone once the text or the agent is another. */
const result = ref<Part[]>([])
/** The copy that Undo takes back; gone as `result` is. */
const copied = shallowRef<CopyRecord | null>(null)
/** Goes up with each such change: what began before it has less to say when it is over. */
let turn = 0

function startOver() {
  turn++
  result.value = []
  copied.value = null
  closeList()
}

function onEdit(text: string) {
  prompts.edit(current.value!, text)
  startOver()
}
watch(current, startOver, { flush: 'sync' })
// Also typed in another window: Undo would take that back, and not the copy.
watch(
  () => item.value?.dirty,
  (isDirty) => {
    if (isDirty) startOver()
  },
  { flush: 'sync' },
)

/**
 * Says what came of something begun in `since` with `agent`: only failures, if typed in since.
 * Nothing at all once another agent is shown, failures included: that was decided (PRD-65), as a
 * result is about the agent it was asked for, and is gone when that one is left.
 */
function tell(agent: string, since: number, parts: Part[]) {
  if (current.value !== agent) return
  result.value = since === turn ? parts : parts.filter(({ tone }) => tone === 'error')
}

const USED_NEXT: Part = { text: texts.promptUsedNext, tone: 'plain' }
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
  startOver()
  const since = turn
  const why = await prompts[how](agent)
  tell(
    agent,
    since,
    why === null
      ? [{ text: texts.promptSaved, tone: 'ok' }, USED_NEXT]
      : [{ text: texts.promptNotSavedWhy(why), tone: 'error' }],
  )
}

function loadTheirs() {
  prompts.loadTheirs(current.value!)
  startOver()
}

function undo() {
  const record = copied.value
  const { dirty } = item.value!
  startOver()
  if (dirty) prompts.revert(current.value!)
  else if (record) void undoCopy(record)
}

/** Failures one after the other, each a sentence of its own. */
const failures = (said: string[]): Part[] =>
  said.map((text, i) => ({
    text: i < said.length - 1 && !/[.!?…]$/.test(text) ? `${text}.` : text,
    tone: 'error',
  }))

/** Those whose prompt is another now are seen as if for the first time. */
function seeAnew(ids: string[]) {
  for (const id of ids) {
    const shared = prompts.list.find((other) => other.id === id)?.sharedWith ?? []
    for (const other of [id, ...shared]) if (other !== current.value) views.delete(other)
  }
}

async function copyTo(ids: string[]) {
  const agent = current.value!
  startOver()
  const since = turn
  const { source, targets, record } = await prompts.copy(agent, ids)
  const done = targets.filter(({ error }) => error === null).map(({ id }) => id)
  seeAnew(done)
  const failed = targets.flatMap(({ id, error }) =>
    error === null ? [] : [texts.promptNotCopied(nameOf(id), error)],
  )
  const parts: Part[] = failures(source === null ? failed : [texts.promptNotSavedWhy(source)])
  if (done.length > 0) {
    parts.unshift({ text: texts.promptCopied(done.map(nameOf)), tone: 'ok' })
    if (failed.length === 0) parts.push(USED_NEXT)
  }
  tell(agent, since, parts)
  if (since === turn) copied.value = record
  await focusCopy()
}

async function undoCopy(record: CopyRecord) {
  const agent = current.value!
  const since = turn
  const failed = await prompts.undoCopy(record)
  const done = record.targets.filter(({ id }) => !failed.some((other) => other.id === id))
  seeAnew(done.map(({ id }) => id))
  const parts = failures(failed.map(({ id, error }) => texts.copyNotUndone(nameOf(id), error)))
  if (done.length > 0) {
    parts.unshift({ text: texts.copyUndone + (failed.length > 0 ? '.' : ''), tone: 'plain' })
  }
  tell(agent, since, parts)
  if (since === turn) copied.value = leftToUndo(record, failed)
}

// --- Copying to other agents ---

const isListOpen = ref(false)
const listEl = useTemplateRef<InstanceType<typeof PromptCopyList>>('list')
const copyEl = useTemplateRef<InstanceType<typeof Btn>>('copy')
const others = computed(() => prompts.list.filter((other) => other.id !== current.value))
const canCopy = computed(
  () =>
    canUse.value && isIdle.value && item.value!.text !== '' && !item.value!.changedOutside,
)
watch(canCopy, (can) => {
  if (!can) closeList()
})

const targets = computed<CopyTarget[]>(() => {
  const from = item.value
  if (!from) return []
  const size = bytesOf(fullOf(from) ?? '')
  return others.value.map((other) => {
    const limit = other.maxBytes
    const isCut = limit !== null && Math.max(size, bytesOf(other.content ?? '')) > limit
    return {
      item: other,
      relation: prompts.relation(from.id, other.id),
      whyNot: whyNotOf(other),
      notes: [...notesOf(other, isCut), ...sharedNote(other)],
    }
  })
})

/** Puts the focus on the button of the list, unless the user put it elsewhere. */
async function focusCopy() {
  await nextTick()
  const now = document.activeElement
  if (now !== null && now !== document.body && now !== rootEl.value) return
  ;(copyEl.value?.$el as HTMLElement | undefined)?.focus({ preventScroll: true })
}

function closeList() {
  if (!isListOpen.value) return
  const had = (listEl.value?.$el as HTMLElement | undefined)?.contains(document.activeElement)
  isListOpen.value = false
  if (!had) return
  // Kept here while the button cannot take it, as it is copied.
  rootEl.value?.focus({ preventScroll: true })
  void focusCopy()
}

defineExpose({
  /** Closes what is open here, one thing at a time; `false` when there is nothing. */
  escape(): boolean {
    if (isListOpen.value) closeList()
    else if (big.value) big.value = false
    else return false
    return true
  },
})

const status = computed<Part[]>(() => {
  if (prompts.busy === 'saving') return [{ text: texts.promptSaving, tone: 'plain' }]
  if (prompts.busy === 'copying') return [{ text: texts.promptCopying, tone: 'plain' }]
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

/** What of it the agent does not read; `isCut`: it is longer than the agent reads. */
function notesOf({ name, maxBytes, instead, overrides }: PromptItem, isCut: boolean): string[] {
  const said = []
  if (isCut && maxBytes !== null) said.push(texts.promptTooLong(name, maxBytes))
  if (overrides && instead !== null) {
    said.push(texts.promptOverridden(name, baseName(machine, instead)))
  }
  return said
}

const sharedNote = ({ sharedWith }: PromptItem) =>
  sharedWith.length > 0 ? [texts.promptShared(sharedWith.map(nameOf))] : []

const notices = computed(() => {
  const about = item.value
  if (about?.state !== 'ok') return []
  const { maxBytes } = about
  const said = notesOf(about, maxBytes !== null && bytesOf(fullOf(about) ?? '') > maxBytes)
  return [...said, ...sharedNote(about)]
})

function whyNotOf(about: PromptItem): string | null {
  if (about.state === 'ok') return null
  if (about.state === 'unreadable') return texts.promptUnreadable(about.error ?? '')
  return texts.promptFolderMissing(parentOf(machine, about.path) ?? about.path)
}
const whyNot = computed(() => item.value && whyNotOf(item.value))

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
          class="h-7 min-w-12 rounded-md px-1 text-[13px] md:min-w-[54px]"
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
      <button
        v-if="item !== null"
        type="button"
        class="inline-grid size-[34px] shrink-0 place-items-center rounded-lg text-muted hover:bg-sunken hover:text-fg"
        :aria-label="big ? texts.makeSmaller : texts.makeBigger"
        :title="big ? texts.makeSmaller : texts.makeBigger"
        data-test="prompt-bigger"
        @click="resize"
      >
        <Icon :name="big ? 'shrink' : 'fit'" :size="18" />
      </button>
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
      <!-- All but the buttons below: the list of agents to copy to may cover it, and nothing more. -->
      <div class="relative flex min-h-0 min-w-0 flex-1 flex-col gap-[9px]">
        <div
          v-show="!big"
          role="tablist"
          :aria-label="texts.agents"
          class="grid shrink-0 grid-cols-[repeat(auto-fit,minmax(62px,1fr))] gap-0.5 rounded-[9px] border border-line bg-sunken p-0.5"
          @keydown="onTabKey"
        >
          <button
            v-for="agent in prompts.list"
            :id="tabId(agent.id)"
            :key="agent.id"
            ref="tabs"
            type="button"
            role="tab"
            class="inline-flex h-8 min-w-0 items-center justify-center gap-0.5 rounded-[7px] px-0.5 text-[13.5px]"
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
        </div>
        <PromptCopyList
          v-if="isListOpen"
          ref="list"
          :from="item"
          :targets="targets"
          @cancel="closeList"
          @copy="copyTo"
        />
      </div>

      <div class="flex shrink-0 flex-wrap items-center justify-end gap-2">
        <p
          class="min-w-0 flex-[1_1_56px] leading-[1.3] text-muted [overflow-wrap:anywhere]"
          role="status"
          data-test="prompt-status"
        >
          <template v-for="({ text, tone }, i) in status" :key="i">
            {{ i > 0 ? ' ' : '' }}<span :class="TONES[tone]">{{ text }}</span>
          </template>
        </p>
        <template v-if="canUse">
          <Btn
            v-if="(item.dirty || copied) && !item.changedOutside"
            :disabled="!isIdle"
            class="max-md:px-2"
            data-test="prompt-undo"
            @click="undo"
          >
            {{ texts.undo }}
          </Btn>
          <Btn
            v-if="others.length > 0"
            ref="copy"
            :disabled="!canCopy"
            :aria-expanded="isListOpen"
            class="max-md:px-2"
            data-test="prompt-copy-to"
            @click="isListOpen ? closeList() : (isListOpen = true)"
          >
            {{ texts.copyTo }}
          </Btn>
          <Btn
            variant="primary"
            :disabled="!canSave"
            class="max-md:px-2"
            data-test="prompt-save"
            @click="saveWith('save')"
          >
            {{ texts.save }}
          </Btn>
        </template>
      </div>
    </template>
  </div>
</template>
