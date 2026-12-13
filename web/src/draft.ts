// What was typed in a conversation when the page locked (PRD-27 decision 10): kept in this tab's
// sessionStorage, so it outlives the lock and reloading the page, and put back when that
// conversation opens again. Only the text not sent yet is kept; sending, signing out and being
// signed out forget it.

/** The sessionStorage key: `{"session": "<id>", "text": "..."}`. */
export const DRAFT_KEY = 'alweice-draft'

interface Draft {
  session: string
  text: string
}

/** Keeps `text` as the draft of `session`, if there is any text. */
export function saveDraft(session: string, text: string): void {
  if (text.trim() === '') return
  try {
    sessionStorage.setItem(DRAFT_KEY, JSON.stringify({ session, text } satisfies Draft))
  } catch {
    // No storage (full or refused): the text is lost, as before PRD-27.
  }
}

/** The draft of `session`, taken out of storage; `null` when there is none for it. */
export function takeDraft(session: string): string | null {
  let draft: Draft | null = null
  try {
    const raw = sessionStorage.getItem(DRAFT_KEY)
    draft = raw === null ? null : (JSON.parse(raw) as Draft)
  } catch {
    return null
  }
  if (draft?.session !== session || typeof draft.text !== 'string') return null
  clearDraft()
  return draft.text
}

/** Forgets the draft. */
export function clearDraft(): void {
  try {
    sessionStorage.removeItem(DRAFT_KEY)
  } catch {
    // Nothing kept.
  }
}
