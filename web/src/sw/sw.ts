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
