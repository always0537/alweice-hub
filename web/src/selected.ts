// The conversation on the address, read the same way by the app, the sidebar and the usage panel.

/** The conversation on the address: its id on `/sessions/<id>`, otherwise null. */
export function selectedSessionId(route: {
  path: string
  params: Record<string, unknown>
}): string | null {
  return route.path.startsWith('/sessions/') ? String(route.params.id) : null
}
