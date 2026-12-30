<script setup lang="ts">
import { computed, inject, nextTick, ref, useTemplateRef, watch } from 'vue'
import type { MachineId } from '../../api'
import { closeCompare, comparing, openCompare, seenHash } from '../../files/edit/compare'
import { focusEditorKey } from '../../files/edit/editor'
import type { EditDoc, Notice } from '../../files/edit/edits'
import { errorReason } from '../../files/notice'
import { encodingLabel } from '../../files/textDoc'
import { nameOf } from '../../files/transfers'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'

const props = defineProps<{ machine: MachineId; path: string; doc: EditDoc }>()

interface Action {
  test: string
  label: string
  act: () => Promise<unknown> | void
  view?: boolean
  disabled?: boolean
}
interface Row {
  kind: Notice['kind']
  text: string
  actions: Action[]
}

const focusEditor = inject(focusEditorKey, () => {})
const barEl = useTemplateRef<HTMLElement>('bar')

function textOf(notice: Notice): string {
  const { detail = '' } = notice
  switch (notice.kind) {
    case 'cannot-keep':
      return texts.editCannotKeep
    case 'no-hub':
      return texts.editNoHub
    case 'offline':
      return texts.editOffline(nameOf(props.machine))
    case 'incompatible':
      return texts.editIncompatible
    case 'deleted':
      return texts.editDeleted
    case 'changed':
      return texts.editChanged
    case 'unencodable':
      return texts.editUnencodable(encodingLabel(props.doc.encoding), detail)
    case 'failed':
      return texts.editFailed(errorReason({ code: detail, message: texts.reasonUnknown }))
  }
}

async function keepMine() {
  const { doc } = props
  const seen = comparing(doc) ? seenHash(doc) : doc.theirsHash
  if (seen !== null) await doc.keepMine(seen)
}

function goBack() {
  closeCompare(props.doc)
  focusEditor()
}

function actionsOf({ kind }: Notice): Action[] {
  const { doc } = props
  switch (kind) {
    case 'deleted':
      return [
        { test: 'edit-save-again', label: texts.editSaveAgain, act: () => doc.saveAgain() },
        { test: 'edit-discard', label: texts.editDiscard, act: () => doc.discard() },
      ]
    case 'changed':
      return [
        comparing(doc)
          ? { test: 'edit-back', label: texts.editBack, act: goBack, view: true }
          : { test: 'edit-compare', label: texts.editCompare, act: () => openCompare(doc), view: true },
        {
          test: 'edit-keep-mine',
          label: texts.editKeepMine,
          act: keepMine,
          disabled: comparing(doc) && !seenHash(doc),
        },
        { test: 'edit-use-theirs', label: texts.editUseTheirs, act: () => doc.useTheirs() },
      ]
    case 'unencodable':
      return [{ test: 'edit-convert', label: texts.editConvert, act: () => doc.convertToUtf8() }]
    case 'failed':
      return [{ test: 'edit-try-again', label: texts.tryAgain, act: () => doc.retry() }]
    default:
      return []
  }
}

const rows = computed(() => {
  const list: Row[] = []
  let withActions = true
  for (let n = props.doc.notice; n; n = n.next ?? null) {
    list.push({ kind: n.kind, text: textOf(n), actions: withActions ? actionsOf(n) : [] })
    withActions = n.kind === 'cannot-keep'
  }
  return list
})

const role = computed(() =>
  ['offline', 'no-hub', 'incompatible'].includes(rows.value[0]?.kind ?? '') ? 'status' : 'alert',
)

const busy = ref(false)

function focusedButton(): HTMLElement | null {
  const el = document.activeElement
  return el instanceof HTMLElement && barEl.value?.contains(el) ? el : null
}

watch(
  () => comparing(props.doc),
  (on) => {
    if (!on && focusedButton()) focusEditor()
  },
)

async function run(action: Action, event: MouseEvent) {
  if (action.view) {
    // Not every browser gives the focus to a button that is pressed.
    ;(event.currentTarget as HTMLElement).focus()
    void action.act()
    return
  }
  if (busy.value) return
  const pressed = focusedButton()
  const compared = comparing(props.doc)
  busy.value = true
  await action.act()
  busy.value = false
  await nextTick()
  const lost = document.activeElement === document.body || document.activeElement === null
  if (!lost) return
  if (pressed?.isConnected) pressed.focus()
  else if (pressed !== null || (compared && props.doc.notice === null)) focusEditor()
}
</script>

<template>
  <!-- Made again when the role changes: a screen reader tells of an alert when it appears. -->
  <div
    v-if="rows.length > 0"
    ref="bar"
    :key="role"
    :role="role"
    class="flex shrink-0 flex-col gap-1.5 border-b border-line bg-sunken px-4 py-1.5 text-[13px] text-muted"
    data-test="edit-bar"
    :data-kind="rows[0]!.kind"
  >
    <div
      v-for="(row, i) in rows"
      :key="row.kind"
      class="flex flex-wrap items-center justify-center gap-x-3 gap-y-1.5"
      :data-test="i > 0 ? 'edit-bar-next' : undefined"
      :data-next="i > 0 ? row.kind : undefined"
    >
      <p class="min-w-0 text-center wrap-anywhere">{{ row.text }}</p>
      <div
        v-if="row.actions.length > 0"
        class="flex flex-wrap justify-center gap-1.5 part-narrow:w-full"
      >
        <Btn
          v-for="(action, at) in row.actions"
          :key="at"
          size="sm"
          :disabled="action.disabled || (busy && !action.view)"
          :data-test="action.test"
          @click="run(action, $event)"
        >
          {{ action.label }}
        </Btn>
      </div>
    </div>
  </div>
</template>
