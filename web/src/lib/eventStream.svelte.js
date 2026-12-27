// Reactive SSE connection store. App calls connectRealtime/disconnectRealtime
// from an effect tied to auth.token, so login/logout/token changes tear down
// and replace the stream without ever opening duplicate connections.

import { apiJSON } from "./api.js";
import { auth, setIdentity } from "./auth.svelte.js";
import { getLocale } from "./i18n.svelte.js";
import { createEventStreamClient, SSE_TOPICS } from "./eventStream.js";

export const realtime = $state({
  status: "offline",
  lastEvent: null,
  lastEventAt: 0,
});

let client = null;
let activeToken = "";
let activeHandler = null;
const listeners = new Set();

export function subscribeRealtime(listener) {
  if (typeof listener !== "function") return () => {};
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function connectRealtime(token = auth.token, { onEvent = null, topics = SSE_TOPICS } = {}) {
  if (!token) {
    disconnectRealtime();
    return null;
  }
  if (client && activeToken === token) {
    if (onEvent) activeHandler = onEvent;
    return client;
  }
  disconnectRealtime();
  activeToken = token;
  activeHandler = onEvent;
  realtime.status = "reconnecting";
  client = createEventStreamClient({
    topics,
    getToken: () => auth.token || token,
    getLocale,
    onState: (status) => {
      realtime.status = status;
    },
    onEvent: (event) => {
      realtime.lastEvent = event;
      realtime.lastEventAt = Date.now();
      if (typeof activeHandler === "function") {
        try {
          activeHandler(event);
        } catch {
          /* a listener failure must not stop the stream */
        }
      }
      for (const listener of listeners) {
        try {
          listener(event);
        } catch {
          /* ignore listener errors */
        }
      }
    },
    onUnauthorized: () => {
      disconnectRealtime();
      // Reuse the existing 401 handling from apiJSON: /api/auth/me clears the
      // token and notice when the session is no longer valid.
      apiJSON("/api/auth/me")
        .then((me) => {
          if (me) setIdentity(me);
        })
        .catch(() => {});
    },
    onUnsupported: () => {
      realtime.status = "offline";
    },
  });
  client.start();
  return client;
}

export function disconnectRealtime(token) {
  if (token !== undefined && token !== activeToken) return;
  if (client) {
    const current = client;
    client = null;
    current.stop();
  }
  activeToken = "";
  activeHandler = null;
  realtime.status = "offline";
}
