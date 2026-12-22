<script setup lang="ts">
// Why what was typed into a file is not saved, above its editor (PRD-40 decision 31), and the
// buttons that settle it. Which notice that is, and what a button leads to, the `EditDoc` knows;
// there is only ever one bar, with a row for each notice under the first.
import { computed, inject, nextTick, ref, useTemplateRef, watch } from 'vue'
import type { MachineId } from '../../api'
import { closeCompare, comparing, openCompare, seenHash } from '../../files/edit/compare'
import { focusEditorKey } from '../../files/edit/editor'
import type { EditDoc, Notice } from '../../files/edit/edits'
import { errorReason } from '../../files/notice'
import { encodingLabel } from '../../files/textDoc'
import { machineOf } from '../../machines'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'

const props = defineProps<{ machine: MachineId; path: string; doc: EditDoc }>()

interface Action {
  test: string
  label: string
  act: () => Promise<unknown> | void
  /** It only changes what is shown, so it also works while another is on its way. */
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

const machineName = () =>
  props.machine === 'local' ? texts.localMachine : (machineOf(props.machine)?.name ?? props.machine)

function textOf(notice: Notice): string {
  const { detail = '' } = notice
  switch (notice.kind) {
    case 'cannot-keep':
      return texts.editCannotKeep
    case 'no-hub':
      return texts.editNoHub
    case 'offline':
      return texts.editOffline(machineName())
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
  // What the user looked at: the notice may be of something newer already.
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
  // Under a file deleted or changed there is only why the choice made about it failed: its own
  // buttons try again, while converting from there would write over what others wrote, unasked.
  let withActions = true
  for (let n = props.doc.notice; n; n = n.next ?? null) {
    list.push({ kind: n.kind, text: textOf(n), actions: withActions ? actionsOf(n) : [] })
    withActions = n.kind === 'cannot-keep'
  }
  return list
})

/** What settles by itself is not worth interrupting a screen reader for. */
const role = computed(() =>
  ['offline', 'no-hub', 'incompatible'].includes(rows.value[0]?.kind ?? '') ? 'status' : 'alert',
)

// Of the call, not of the notice: that may become another one while the call is on its way.
const busy = ref(false)

/** The button of the bar that has the focus. */
function focusedButton(): HTMLElement | null {
  const el = document.activeElement
  return el instanceof HTMLElement && barEl.value?.contains(el) ? el : null
}

// Before the bar is drawn again, which may take the button with the focus away.
watch(
  () => comparing(props.doc),
  (on) => {
    if (!on && focusedButton()) focusEditor()
  },
)

async function run(action: Action, event: MouseEvent) {
  if (action.view) {
    // Compare is Back to editing next, the same element; not every browser gives it the focus.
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
  // Disabled or gone, it lost the focus; the user may have put it elsewhere since.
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
        class="flex flex-wrap justify-center gap-1.5 max-md:w-full"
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
