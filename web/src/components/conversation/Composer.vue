<script setup lang="ts">
// The field to write in, as in V1: the model, effort and permission mode chips and the details
// button on the toolbar under it, and on the right one round button in one place, Send while no turn runs
// and Stop while one does. On a computer Enter sends (also while a turn runs) and
// Shift+Enter goes to the next line. On a phone or tablet (`touchPrimary`), whose keyboard has no
// Shift+Enter, Enter goes to the next line and only Send sends, so while a turn runs Send shows
// right of Stop; the hint under the field, which speaks of Enter, is not shown there. On both, Enter while an input method is composing goes to
// the next line. The view holds what is typed and does the sending; this only shows it. Left of
// Send or Stop, the context the agent last said it uses, once it has said, and the compact button
// (PRD-21): it compacts the conversation, also with nothing typed, and cannot be pressed while a
// compaction is queued or running, or while sending.
// Typing `/` at the very start lists the Hub's commands whose names start with what follows it
// (`SlashMenu`), while the caret is before the first space: the arrow keys select one, Enter or Tab
// puts `/<name> ` in the field, Escape closes the list until the text changes. Nothing is selected
// when it opens, so Enter does what it does without the list (sends, or a new line on a phone)
// unless one was selected. The commands the web app itself runs are not sent, and `SlashMenu` is
// closed while one is typed. `/plugins` (PRD-54) and `/reload` (PRD-74) are carried out by the view
// once they are sent; for `/resume` (PRD-48) the list of earlier conversations (`EarlierMenu`) is
// open while it is typed.
// The view reads and filters it and says when it is open; here the first one is selected whenever it
// changed, Enter opens the selected one, also on a phone, and Escape closes it. Tab and Shift+Enter
// are the field's own. While the picked one is being opened the list stays and the field cannot be
// typed in: it is emptied once that is done, and words typed meanwhile would be lost.
// Pictures (PRD-51) are pasted into the field or, on a phone or tablet, chosen with the button; a
// computer has no button (PRD-70). The view keeps them and takes those dropped, and the files
// dragged from a file list. Pasting something
// with text in it (a part of a Word document comes with a picture of it) pastes the text, as always.
import { computed, nextTick, ref, useId, useTemplateRef, watch } from 'vue'
import type { Choice, CommandSpec, ContextUsage } from '../../api'
import { parseWebCommand } from '../../commands'
import type { EarlierList, EarlierRow } from '../../earlier'
import type { PendingPicture } from '../../pendingPictures'
import { texts } from '../../texts'
import { touchPrimary } from '../../touch'
import Icon from '../ui/Icon.vue'
import Select from '../ui/Select.vue'
import ComposerPictures from './ComposerPictures.vue'
import ContextMeter from './ContextMeter.vue'
import EarlierMenu from './EarlierMenu.vue'
import SlashMenu from './SlashMenu.vue'

const props = defineProps<{
  turnRunning: boolean
  canSend: boolean
  stopping: boolean
  models: Choice[] | null | undefined
  model: string | null | undefined
  // Both missing from an older core.
  efforts?: Choice[] | null
  effort?: string | null
  modes: Choice[] | null | undefined
  mode: string | null | undefined
  sendError: string
  stopError: string
  switchError: string
  // Missing is the same as null: no meter.
  usage?: ContextUsage | null
  // A compaction is queued or running (`compactionBusy`).
  compactBusy: boolean
  // Something typed or a command is on its way to the core.
  sending: boolean
  // The Hub's commands, as the core lists them; `null` until read.
  commands: CommandSpec[] | null
  // The list of earlier conversations; missing or `null` while closed.
  earlier?: EarlierList | null
  // Whether pictures can be added.
  takesPictures?: boolean
  // Those added and not sent yet.
  pictures?: readonly PendingPicture[]
  // More were added than a message can have.
  tooManyPictures?: boolean
  // The full paths of the files added and not sent yet.
  files?: readonly string[]
  // Why some of what was dropped last was not added.
  notAdded?: readonly string[]
}>()
const text = defineModel<string>({ required: true })
const emit = defineEmits<{
  send: []
  stop: []
  pickModel: [id: string]
  pickEffort: [id: string]
  pickMode: [id: string]
  compact: []
  // `/` was typed before the command list was read.
  loadCommands: []
  pickEarlier: [row: EarlierRow]
  closeEarlier: []
  addPictures: [files: File[]]
  removePicture: [picture: PendingPicture]
  retryPicture: [picture: PendingPicture]
  removeFile: [path: string]
}>()

// A chip only shows once the agent has said what is in use: a guess would show the wrong
// model, effort or mode. A current value the list doesn't have (a model id a turn named) is added as is.
const asOptions = (list: Choice[] | null | undefined, current: string | null | undefined) => {
  if (!current || !list || list.length === 0) return []
  const options = list.map((c) => ({ id: c.id, label: c.name }))
  if (!options.some((o) => o.id === current)) options.unshift({ id: current, label: current })
  return options
}
const modelOptions = computed(() => asOptions(props.models, props.model))
const effortOptions = computed(() => asOptions(props.efforts, props.effort))
const modeOptions = computed(() => asOptions(props.modes, props.mode))

// The command list under `/`.
const field = useTemplateRef<HTMLTextAreaElement>('field')
// Several composers can be on the page: an id is only this one's with what `useId` gives.
const uid = useId()
const modelId = `${uid}-session-model`
const effortId = `${uid}-session-effort`
const modeId = `${uid}-session-mode`
const slashListId = `${uid}-slash-menu`
const optionId = (spec: CommandSpec) => `${uid}-slash-option-${spec.name}`
const earlierListId = `${uid}-earlier-menu`
const earlierOptionId = (index: number) => `${uid}-earlier-option-${index}`

defineExpose({
  focus: () => field.value?.focus(),
  blur: () => field.value?.blur(),
})

// Where the caret is, read again as the field is typed in, clicked or selected in.
const caret = ref(0)
// The text the list was closed on with Escape: it stays closed until the text changes.
const dismissed = ref<string | null>(null)
// The selected command; -1 for none.
const active = ref(-1)

function readCaret() {
  caret.value = field.value?.selectionStart ?? text.value.length
}

/** What is typed after `/` up to the first whitespace; `null` when no list is to show. */
const typedName = computed(() => {
  const t = text.value
  if (!t.startsWith('/') || parseWebCommand(t, props.commands)) return null
  const space = t.search(/\s/)
  if (space !== -1 && caret.value > space) return null
  return t.slice(1, space === -1 ? undefined : space)
})
const matches = computed(() => {
  const name = typedName.value
  if (name === null || !props.commands) return []
  return props.commands.filter((c) => c.name.startsWith(name))
})
const menuOpen = computed(() => dismissed.value !== text.value && matches.value.length > 0)
const earlierActive = ref(0)
const earlierRows = computed(() => props.earlier?.rows ?? [])

const listId = computed(() => (props.earlier ? earlierListId : slashListId))
const activeId = computed(() => {
  if (props.earlier) {
    return earlierRows.value[earlierActive.value] ? earlierOptionId(earlierActive.value) : undefined
  }
  const spec = menuOpen.value ? matches.value[active.value] : undefined
  return spec ? optionId(spec) : undefined
})

// What is typed changed: the list may open again, with nothing selected.
watch(text, () => {
  dismissed.value = null
  if (field.value !== document.activeElement) caret.value = text.value.length
})
watch(typedName, (name) => {
  active.value = -1
  if (name !== null && props.commands === null) emit('loadCommands')
})

// By what is in it, not by the list itself: a new time or name on the sidebar moves nothing.
watch([text, () => earlierRows.value.map((row) => row.id).join('\n')], () => {
  earlierActive.value = 0
})

async function pick(spec: CommandSpec) {
  const picked = `/${spec.name} `
  // The caret goes to the end, after the space: the list closes.
  caret.value = picked.length
  text.value = picked
  active.value = -1
  await nextTick()
  const el = field.value
  if (!el) return
  el.focus()
  el.setSelectionRange(text.value.length, text.value.length)
  readCaret()
}

/** The keys the open command list takes; answers whether it took this one. */
function onMenuKey(e: KeyboardEvent): boolean {
  if (!menuOpen.value || e.isComposing) return false
  const count = matches.value.length
  switch (e.key) {
    case 'ArrowDown':
      active.value = active.value + 1 >= count ? 0 : active.value + 1
      return true
    case 'ArrowUp':
      active.value = active.value <= 0 ? count - 1 : active.value - 1
      return true
    case 'Escape':
      dismissed.value = text.value
      return true
    case 'Enter':
    case 'Tab': {
      // Nothing selected: Enter and Tab do what they do without the list.
      const spec = matches.value[active.value]
      if (!spec || e.shiftKey) return false
      void pick(spec)
      return true
    }
  }
  return false
}

function pickEarlier(row: EarlierRow | undefined) {
  if (row && !props.earlier?.busy) emit('pickEarlier', row)
}

/** The same for the list of earlier conversations. */
function onEarlierKey(e: KeyboardEvent): boolean {
  if (!props.earlier || e.isComposing) return false
  if (e.key === 'Escape') {
    if (!props.earlier.busy) emit('closeEarlier')
    return true
  }
  const count = earlierRows.value.length
  // Nothing to pick: the keys do what they do without the list.
  if (count === 0) return false
  switch (e.key) {
    case 'ArrowDown':
      if (!props.earlier.busy) earlierActive.value = (earlierActive.value + 1) % count
      return true
    case 'ArrowUp':
      if (!props.earlier.busy) earlierActive.value = (earlierActive.value + count - 1) % count
      return true
    case 'Enter':
      if (e.shiftKey) return false
      pickEarlier(earlierRows.value[earlierActive.value])
      return true
  }
  return false
}

// Read once: the device does not change while the field is shown.
const onTouch = touchPrimary()

function onKey(e: KeyboardEvent) {
  if (onEarlierKey(e) || onMenuKey(e)) {
    e.preventDefault()
    return
  }
  if (e.key !== 'Enter' || e.shiftKey || e.isComposing) return
  // A phone or tablet: the browser goes to the next line.
  if (onTouch) return
  e.preventDefault()
  emit('send')
}

function onPaste(e: ClipboardEvent) {
  const data = e.clipboardData
  if (!props.takesPictures || !data || data.getData('text/plain') !== '') return
  const pictures = [...data.files].filter((f) => f.type.startsWith('image/'))
  if (pictures.length === 0) return
  e.preventDefault()
  emit('addPictures', pictures)
}

const pictureInput = useTemplateRef<HTMLInputElement>('pictureInput')
const pictureButton = useTemplateRef<HTMLButtonElement>('pictureButton')

function onChosen() {
  const input = pictureInput.value!
  const files = [...(input.files ?? [])]
  // Emptied so choosing the same files again is a change too.
  input.value = ''
  if (files.length === 0) return
  emit('addPictures', files)
}

const round =
  'inline-grid size-8 shrink-0 place-items-center rounded-full bg-fg text-bg transition-colors duration-100 enabled:hover:opacity-85 disabled:opacity-40'
// With three menus a narrow toolbar shares its width between them, however long their names are, so
// that some of each can be read; what still does not fit goes on a second line.
const isCrowded = computed(() => effortOptions.value.length > 0)
const menuBox = computed(() => (isCrowded.value ? 'min-w-0 max-w-max flex-[1_1_76px]' : 'min-w-0'))
const errorText = 'text-[13px] text-error'
// An icon button without a background, unlike Send and Stop.
const plain =
  'inline-grid size-8 shrink-0 place-items-center rounded-full text-muted transition-colors duration-100 enabled:hover:bg-sunken enabled:hover:text-fg disabled:opacity-40'
</script>

<template>
  <div data-test="chat">
    <div
      class="relative rounded-xl border border-line bg-surface shadow-sm transition-colors duration-150 focus-within:border-line-strong motion-reduce:transition-none"
    >
      <SlashMenu
        v-if="menuOpen"
        :commands="matches"
        :active="active"
        :list-id="slashListId"
        :option-id="optionId"
        @pick="pick"
      />
      <EarlierMenu
        v-if="earlier"
        :rows="earlier.rows"
        :status="earlier.status"
        :active="earlierActive"
        :busy="earlier.busy"
        :list-id="earlierListId"
        :option-id="earlierOptionId"
        @pick="pickEarlier"
      />
      <ComposerPictures
        :pictures="pictures ?? []"
        :files="files ?? []"
        @remove="emit('removePicture', $event)"
        @retry="emit('retryPicture', $event)"
        @remove-file="emit('removeFile', $event)"
        @emptied="(pictureButton ?? field)?.focus()"
      />
      <textarea
        ref="field"
        v-model="text"
        role="combobox"
        aria-autocomplete="list"
        :aria-expanded="menuOpen || !!earlier"
        :aria-controls="listId"
        :aria-activedescendant="activeId"
        :readonly="earlier?.busy"
        rows="2"
        :aria-label="turnRunning ? texts.messagePlaceholderBusy : texts.messagePlaceholder"
        :placeholder="turnRunning ? texts.messagePlaceholderBusy : texts.messagePlaceholder"
        class="scroll-thin block max-h-[220px] min-h-14 w-full resize-none overflow-y-auto rounded-t-xl bg-transparent px-4 pt-3 pb-1 text-[14px] leading-[1.6] text-fg outline-none placeholder:text-faint"
        data-test="chat-input"
        @keydown="onKey"
        @paste="onPaste"
        @input="readCaret"
        @keyup="readCaret"
        @click="readCaret"
        @select="readCaret"
      />
      <!-- Too narrow for both, the buttons on the right go on a line of their own. -->
      <div class="flex min-w-0 flex-wrap items-center gap-1 px-2 pt-1 pb-2">
        <div
          class="flex min-w-0 items-center gap-1"
          :class="isCrowded ? 'flex-[1_1_270px] flex-wrap' : 'flex-[1_1_150px]'"
        >
          <template v-if="takesPictures && onTouch">
            <input
              ref="pictureInput"
              type="file"
              accept="image/*"
              multiple
              class="hidden"
              tabindex="-1"
              aria-hidden="true"
              data-test="picture-input"
              @change="onChosen"
            />
            <button
              ref="pictureButton"
              type="button"
              :class="plain"
              :aria-label="texts.addPictures"
              :data-tip="texts.addPictures"
              data-test="add-pictures"
              @click="pictureInput?.click()"
            >
              <Icon name="picture" :size="15" />
            </button>
          </template>
          <span :id="`${modelId}-label`" class="sr-only">{{ texts.modelLabel }}</span>
          <span :id="`${effortId}-label`" class="sr-only">{{ texts.effortLabel }}</span>
          <span :id="`${modeId}-label`" class="sr-only">{{ texts.permissionMode }}</span>
          <span v-if="modelOptions.length > 0" :class="menuBox" data-test="model-menu">
            <Select
              :id="modelId"
              variant="chip"
              :model-value="model ?? ''"
              :options="modelOptions"
              :labelledby="`${modelId}-label`"
              @update:model-value="emit('pickModel', $event)"
            />
          </span>
          <span v-if="effortOptions.length > 0" :class="menuBox" data-test="effort-menu">
            <Select
              :id="effortId"
              variant="chip"
              :model-value="effort ?? ''"
              :options="effortOptions"
              :labelledby="`${effortId}-label`"
              @update:model-value="emit('pickEffort', $event)"
            />
          </span>
          <span v-if="modeOptions.length > 0" :class="menuBox" data-test="mode-menu">
            <Select
              :id="modeId"
              variant="chip"
              icon="shield"
              :model-value="mode ?? ''"
              :options="modeOptions"
              :labelledby="`${modeId}-label`"
              @update:model-value="emit('pickMode', $event)"
            />
          </span>
          <slot name="more" />
        </div>
        <div class="ml-auto flex shrink-0 items-center gap-2">
          <ContextMeter v-if="usage" :usage="usage" />
          <button
            type="button"
            :class="plain"
            :disabled="compactBusy || sending"
            :aria-label="texts.compactConversation"
            :data-tip="compactBusy ? texts.compactionBusy : texts.compactConversation"
            data-test="compact"
            @click="emit('compact')"
          >
            <Icon name="compact" :size="15" />
          </button>
          <span v-if="stopping" class="text-[12.5px] text-muted" aria-hidden="true">{{
            texts.stopping
          }}</span>
          <button
            v-if="turnRunning"
            type="button"
            :class="round"
            :disabled="stopping"
            :aria-label="stopping ? texts.stopping : texts.stop"
            :data-tip="stopping ? texts.stopping : texts.stop"
            data-test="stop"
            @click="emit('stop')"
          >
            <Icon name="stop" :size="14" />
          </button>
          <!-- On a phone or tablet Enter does not send, so Send stays beside Stop. -->
          <button
            v-if="!turnRunning || onTouch"
            type="button"
            :class="round"
            :disabled="!canSend"
            :aria-label="texts.send"
            :data-tip="texts.send"
            data-test="send"
            @click="emit('send')"
          >
            <Icon name="send" :size="15" />
          </button>
        </div>
      </div>
    </div>
    <p v-if="switchError" :class="[errorText, 'mt-1.5']" role="alert" data-test="switch-error">
      {{ switchError }}
    </p>
    <p
      v-if="tooManyPictures"
      :class="[errorText, 'mt-1.5']"
      role="alert"
      data-test="too-many-pictures"
    >
      {{ texts.tooManyPictures }}
    </p>
    <p
      v-for="why in notAdded"
      :key="why"
      :class="[errorText, 'mt-1.5']"
      role="alert"
      data-test="not-added"
    >
      {{ why }}
    </p>
    <p
      v-if="sendError"
      :class="[errorText, 'mt-1.5 break-words whitespace-pre-line']"
      role="alert"
      data-test="send-error"
    >
      {{ sendError }}
    </p>
    <p v-if="stopError" :class="[errorText, 'mt-1.5']" role="alert" data-test="stop-error">
      {{ stopError }}
    </p>
    <p v-if="!onTouch" class="mt-1.5 px-1 text-[12px] text-faint" data-test="chat-hint">
      {{ texts.messageHint }}
    </p>
  </div>
</template>
