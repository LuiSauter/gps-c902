// Browser push (T7 client side): registers public/sw.js, subscribes with the server's VAPID
// key and posts the subscription to /api/push/subscribe; turning it off sends
// DELETE /api/push/subscribe {endpoint} and unsubscribes the browser.
import { ApiError, api } from '../api/client';
import { MOCK } from '../api/runtime';
import type { PushSubscriptionBody } from '../api/types';

export type PushSupport = 'ok' | 'mock' | 'unsupported';

export function pushSupport(): PushSupport {
  if (MOCK) return 'mock';
  if (typeof window === 'undefined' || !('serviceWorker' in navigator) || !('PushManager' in window) || !('Notification' in window)) {
    return 'unsupported';
  }
  return 'ok';
}

export function isIos(): boolean {
  return /iPad|iPhone|iPod/.test(navigator.userAgent) || (navigator.platform === 'MacIntel' && navigator.maxTouchPoints > 1);
}

export function urlBase64ToUint8Array(base64url: string): Uint8Array<ArrayBuffer> {
  const padding = '='.repeat((4 - (base64url.length % 4)) % 4);
  const base64 = (base64url + padding).replace(/-/g, '+').replace(/_/g, '/');
  const raw = atob(base64);
  const out = new Uint8Array(new ArrayBuffer(raw.length));
  for (let i = 0; i < raw.length; i += 1) out[i] = raw.charCodeAt(i);
  return out;
}

export function subscriptionBody(sub: PushSubscription): PushSubscriptionBody {
  const json = sub.toJSON();
  return { endpoint: sub.endpoint, keys: { p256dh: json.keys?.p256dh ?? '', auth: json.keys?.auth ?? '' } };
}

async function registration(): Promise<ServiceWorkerRegistration> {
  const existing = await navigator.serviceWorker.getRegistration('/');
  return existing ?? navigator.serviceWorker.register('/sw.js', { scope: '/' });
}

export async function currentSubscription(): Promise<PushSubscription | null> {
  if (pushSupport() !== 'ok') return null;
  const reg = await navigator.serviceWorker.getRegistration('/');
  return (await reg?.pushManager.getSubscription()) ?? null;
}

export async function enablePush(): Promise<void> {
  const permission = await Notification.requestPermission();
  if (permission !== 'granted') throw new Error('permission_denied');
  const reg = await registration();
  await navigator.serviceWorker.ready;
  const { key: vapidKey } = await api.vapidPublicKey();
  const sub =
    (await reg.pushManager.getSubscription()) ??
    (await reg.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: urlBase64ToUint8Array(vapidKey) }));
  await api.pushSubscribe(subscriptionBody(sub));
}

/**
 * Removes the subscription on the server first, then in the browser (nothing changes if the server refuses).
 * A 404 means the server has push disabled (no VAPID keys): there is nothing to remove there.
 */
export async function disablePush(): Promise<void> {
  const sub = await currentSubscription();
  if (!sub) return;
  try {
    await api.pushUnsubscribe({ endpoint: sub.endpoint });
  } catch (e) {
    if (!(e instanceof ApiError && e.status === 404)) throw e;
  }
  await sub.unsubscribe();
}
