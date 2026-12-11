// A stand-in for fetch that records every request, for tests of the API client and pages.
import type { FetchLike } from '../api/client';

export interface RecordedRequest {
  url: string;
  init: RequestInit;
}

export interface RecordingFetch {
  /** Pass to `setTransport`. */
  fetch: FetchLike;
  /** Every request, in order. */
  calls: RecordedRequest[];
}

export function recordFetch(respond: (url: string, init: RequestInit) => Response | Promise<Response>): RecordingFetch {
  const calls: RecordedRequest[] = [];
  return {
    calls,
    fetch: async (url, init) => {
      calls.push({ url, init });
      return respond(url, init);
    },
  };
}

/** The JSON body of a recorded request. */
export function bodyOf(call: RecordedRequest | undefined): unknown {
  return JSON.parse(String(call?.init.body));
}
