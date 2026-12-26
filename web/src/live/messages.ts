// Fan-out of every live message to subscribers (live-playback L5.1): the live map feeds its
// playback from each `position` message, not only from the cached `last_position`.
import type { LiveMessage } from '../api/types';

export type LiveListener = (msg: LiveMessage) => void;

export interface LiveMessages {
  /** Returns the unsubscribe function. */
  subscribe(listener: LiveListener): () => void;
  publish(msg: LiveMessage): void;
}

export function createLiveMessages(): LiveMessages {
  const listeners = new Set<LiveListener>();
  return {
    subscribe(listener) {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
    publish(msg) {
      for (const l of [...listeners]) l(msg);
    },
  };
}
