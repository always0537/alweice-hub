// Calls to the core's API. Every failure ends up in one of three places:
// - the core cannot be reached or answers 5xx → the whole app shows "Can't reach" with Retry;
// - 401 other than a wrong password → signed out, back to /login with a notice;
// - anything else → an ApiError whose message (written by the core) the caller shows.

import { session } from './session'

/** The API version this web app was built for; `GET /api/auth/state` must report the same. */
export const API_VERSION = 1

export class ApiError extends Error {
  constructor(
    readonly status: number,
    readonly code: string,
    message: string,
  ) {
    super(message)
  }
}

/** The core could not be reached, or failed (5xx). Already shown by the app. */
export class Unreachable extends Error {}

export interface AuthState {
  api: number
  passwordSet: boolean
  signedIn: boolean
}

async function errorOf(res: Response): Promise<ApiError> {
  try {
    const body = await res.json()
    return new ApiError(res.status, String(body.error.code), String(body.error.message))
  } catch {
    return new ApiError(res.status, '', res.statusText)
  }
}

/**
 * One API call. Non-GET requests always carry `Content-Type: application/json`, also without a
 * body: the core refuses anything else.
 */
export async function request(method: string, path: string, body?: unknown): Promise<Response> {
  const init: RequestInit = { method, credentials: 'same-origin', headers: {} }
  if (method !== 'GET') {
    init.headers = { 'Content-Type': 'application/json' }
    if (body !== undefined) init.body = JSON.stringify(body)
  }
  let res: Response
  try {
    res = await fetch(path, init)
  } catch {
    session.phase = 'unreachable'
    throw new Unreachable()
  }
  if (res.status >= 500) {
    session.phase = 'unreachable'
    throw new Unreachable()
  }
  if (res.ok) return res
  const err = await errorOf(res)
  if (err.status === 401 && err.code !== 'WRONG_PASSWORD') {
    session.signedIn = false
    session.signedOutNotice = true
  } else if (err.code === 'NO_PASSWORD') {
    session.passwordSet = false
    session.signedIn = false
  }
  throw err
}

export async function getAuthState(): Promise<AuthState> {
  const res = await request('GET', '/api/auth/state')
  return (await res.json()) as AuthState
}

export async function login(password: string): Promise<void> {
  await request('POST', '/api/auth/login', { password })
}

export async function logout(): Promise<void> {
  await request('POST', '/api/auth/logout')
}
