// Every text the web app shows. Error messages from the core are shown as the core sent them.
export const texts = {
  appName: 'Alweice Hub',
  loading: 'Loading…',
  noPassword: 'Set a password first: run alweice-hub password set in a terminal.',
  passwordLabel: 'Password',
  signIn: 'Sign in',
  signOut: 'Sign out',
  signedOut: 'Signed out. Please sign in again.',
  unreachable: "Can't reach Alweice Hub. Is alweice-hub serve still running?",
  retry: 'Retry',
  mismatch:
    "This web app doesn't match the running core. Rebuild or reinstall so they are the same version.",
  agentsTitle: 'Agents',
} as const
