// The service worker (PRD-25), built on its own into dist/sw.js as a classic script
// (vite.sw.config.ts). It only hooks up the events; what each does is in handlers.ts. No
// `fetch` handler, on purpose (see there). No `message` handler either: it takes nothing from
// the pages but their answers on the channels it opens itself.

import {
  onActivate,
  onInstall,
  onNotificationClick,
  onPush,
  onSubscriptionChange,
  type SwScope,
} from './handlers'

const scope = self as unknown as SwScope

scope.addEventListener('install', () => onInstall(scope))
scope.addEventListener('activate', (e) => onActivate(scope, e))
scope.addEventListener('push', (e) => onPush(scope, e))
scope.addEventListener('notificationclick', (e) => onNotificationClick(scope, e))
scope.addEventListener('pushsubscriptionchange', (e) => onSubscriptionChange(scope, e))
