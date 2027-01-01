<script setup lang="ts">
// What is copied from Word comes with a picture of it: with text in it, only the text is pasted.
import { computed, nextTick, ref, useId, useTemplateRef, watch } from 'vue'
import type { Choice, CommandSpec, ContextUsage, Session } from '../../api'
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
  session: Session
  turnRunning: boolean
  canSend: boolean
  stopping: boolean
  models: Choice[] | null | undefined
  model: string | null | undefined
  efforts?: Choice[] | null
  effort?: string | null
  modes: Choice[] | null | undefined
  mode: string | null | undefined
  sendError: string
  stopError: string
  switchError: string
  usage?: ContextUsage | null
  compactBusy: boolean
  sending: boolean
  commands: CommandSpec[] | null
  earlier?: EarlierList | null
  takesPictures?: boolean
  pictures?: readonly PendingPicture[]
  tooManyPictures?: boolean
  files?: readonly string[]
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
  loadCommands: []
  pickEarlier: [row: EarlierRow]
  closeEarlier: []
  addPictures: [files: File[]]
  removePicture: [picture: PendingPicture]
  retryPicture: [picture: PendingPicture]
  removeFile: [path: string]
}>()

const asOptions = (list: Choice[] | null | undefined, current: string | null | undefined) => {
  if (!current || !list || list.length === 0) return []
  const options = list.map((c) => ({ id: c.id, label: c.name }))
  if (!options.some((o) => o.id === current)) options.unshift({ id: current, label: current })
  return options
}
const modelOptions = computed(() => asOptions(props.models, props.model))
const effortOptions = computed(() => asOptions(props.efforts, props.effort))
const modeOptions = computed(() => asOptions(props.modes, props.mode))

const field = useTemplateRef<HTMLTextAreaElement>('field')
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

const caret = ref(0)
const dismissed = ref<string | null>(null)
const active = ref(-1)

function readCaret() {
  caret.value = field.value?.selectionStart ?? text.value.length
}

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

watch(text, () => {
  dismissed.value = null
  if (field.value !== document.activeElement) caret.value = text.value.length
})
watch(typedName, (name) => {
  active.value = -1
  if (name !== null && props.commands === null) emit('loadCommands')
})

watch([text, () => earlierRows.value.map((row) => row.id).join('\n')], () => {
  earlierActive.value = 0
})

async function pick(spec: CommandSpec) {
  const picked = `/${spec.name} `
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

function onEarlierKey(e: KeyboardEvent): boolean {
  if (!props.earlier || e.isComposing) return false
  if (e.key === 'Escape') {
    if (!props.earlier.busy) emit('closeEarlier')
    return true
  }
  const count = earlierRows.value.length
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

const onTouch = touchPrimary()

function onKey(e: KeyboardEvent) {
  if (onEarlierKey(e) || onMenuKey(e)) {
    e.preventDefault()
    return
  }
  if (e.key !== 'Enter' || e.shiftKey || e.isComposing) return
  // A phone's keyboard has no Shift+Enter: there Enter goes to the next line.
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
const isCrowded = computed(() => effortOptions.value.length > 0)
const menuBox = computed(() => (isCrowded.value ? 'min-w-0 max-w-max flex-[1_1_76px]' : 'min-w-0'))
const errorText = 'text-[13px] text-error'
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
          <ContextMeter v-if="usage" :key="session.id" :usage="usage" :session="session" />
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
