// Pure SSE client helpers for the web console: incremental parser,
// reconnection backoff, Last-Event-ID handling, topic mapping and a small
// fetch-streaming client with a polling fallback signal.

export const SSE_TOPICS = Object.freeze([
  "audit",
  "alarms",
  "agents",
  "backups",
  "reports",
  "archive",
  "integrity",
  "settings",
  "security",
]);

export const EVENT_TOPICS = Object.freeze({
  "audit.events": "audit",
  "incident.opened": "alarms",
  "incident.updated": "alarms",
  "incident.acknowledged": "alarms",
  "incident.closed": "alarms",
  "agent.status": "agents",
  "backup.started": "backups",
  "backup.finished": "backups",
  "backup.failed": "backups",
  "report.generated": "reports",
  "archive.updated": "archive",
  "integrity.seal_created": "integrity",
  "integrity.seal_failed": "integrity",
  "settings.changed": "settings",
  "security.changed": "security",
});

export function normalizeTopics(topics) {
  if (!topics) return [];
  const list = Array.isArray(topics) ? topics : typeof topics === "string" ? topics.split(",") : [];
  const seen = new Set();
  const out = [];
  for (const item of list) {
    const value = String(item || "").trim();
    if (!value || seen.has(value)) continue;
    seen.add(value);
    out.push(value);
  }
  return out;
}

export function topicForEvent(type) {
  if (!type) return null;
  return Object.hasOwn(EVENT_TOPICS, type) ? EVENT_TOPICS[type] : null;
}

export function eventMatchesTopics(type, topics) {
  if (type === "ready" || type === "resync") return true;
  const list = normalizeTopics(topics);
  if (list.length === 0) return true;
  const topic = topicForEvent(type);
  if (!topic) return false;
  return list.includes(topic);
}

export function buildStreamUrl({ base = "/api/stream", topics = [], lastEventId = "" } = {}) {
  const parts = [];
  const list = normalizeTopics(topics);
  if (list.length) parts.push("topics=" + list.map(encodeURIComponent).join(","));
  if (lastEventId !== undefined && lastEventId !== null && String(lastEventId) !== "") {
    parts.push("last_event_id=" + encodeURIComponent(String(lastEventId)));
  }
  if (!parts.length) return base;
  return base + (base.includes("?") ? "&" : "?") + parts.join("&");
}

export function buildStreamHeaders({ token = "", locale = "es", lastEventId = "" } = {}) {
  const headers = {
    Accept: "text/event-stream",
    "Accept-Language": locale || "es",
  };
  if (token) headers.Authorization = "Bearer " + token;
  if (lastEventId !== undefined && lastEventId !== null && String(lastEventId) !== "") {
    headers["Last-Event-ID"] = String(lastEventId);
  }
  return headers;
}

export function reconnectDelay(
  attempt,
  { baseMs = 1000, maxMs = 30000, jitter = 0.2, random = Math.random } = {}
) {
  const n = Math.max(0, Math.floor(Number(attempt) || 0));
  const base = Math.min(maxMs, baseMs * 2 ** Math.min(n, 30));
  const sample = Math.max(0, Math.min(1, Number(random()) || 0));
  return Math.round(base + base * jitter * sample);
}

// Incremental SSE parser. push(chunk) accepts strings or byte chunks and
// returns complete frames; comments/heartbeats are ignored. flush() emits a
// final unterminated frame at end of stream.
export class SSEParser {
  constructor() {
    this.buffer = "";
    this.data = [];
    this.event = "";
    this.id = "";
    this.retry = null;
    this.lastEventId = "";
    this.lastRetry = null;
    this.decoder = null;
    this.started = false;
  }

  push(chunk) {
    let text;
    if (typeof chunk === "string") {
      text = chunk;
    } else if (chunk !== undefined && chunk !== null) {
      if (typeof TextDecoder === "undefined") {
        text = String(chunk);
      } else {
        if (!this.decoder) this.decoder = new TextDecoder("utf-8");
        text = this.decoder.decode(chunk, { stream: true });
      }
    } else {
      text = "";
    }
    if (!this.started) {
      this.started = true;
      if (text.charCodeAt(0) === 0xfeff) text = text.slice(1);
    }
    this.buffer += text;
    const frames = [];
    this.drain(frames, false);
    return frames;
  }

  flush() {
    const frames = [];
    this.drain(frames, true);
    if (this.buffer) {
      const line = this.buffer;
      this.buffer = "";
      const frame = this.processLine(line);
      if (frame) frames.push(frame);
    }
    const last = this.dispatch();
    if (last) frames.push(last);
    return frames;
  }

  drain(frames, final) {
    let index = 0;
    while (index < this.buffer.length) {
      let newline = -1;
      let skip = 1;
      for (let i = index; i < this.buffer.length; i++) {
        const ch = this.buffer[i];
        if (ch === "\n") {
          newline = i;
          skip = 1;
          break;
        }
        if (ch === "\r") {
          if (i === this.buffer.length - 1 && !final) {
            this.buffer = this.buffer.slice(index);
            return;
          }
          newline = i;
          skip = this.buffer[i + 1] === "\n" ? 2 : 1;
          break;
        }
      }
      if (newline === -1) {
        if (final && index < this.buffer.length) {
          const line = this.buffer.slice(index);
          this.buffer = "";
          const frame = this.processLine(line);
          if (frame) frames.push(frame);
        } else {
          this.buffer = this.buffer.slice(index);
        }
        return;
      }
      const line = this.buffer.slice(index, newline);
      index = newline + skip;
      const frame = this.processLine(line);
      if (frame) frames.push(frame);
    }
    this.buffer = this.buffer.slice(index);
  }

  processLine(line) {
    if (line === "") return this.dispatch();
    if (line.startsWith(":")) return null;
    const colon = line.indexOf(":");
    let field;
    let value;
    if (colon === -1) {
      field = line;
      value = "";
    } else {
      field = line.slice(0, colon);
      value = line.slice(colon + 1);
      if (value.startsWith(" ")) value = value.slice(1);
    }
    if (field === "data") {
      this.data.push(value);
    } else if (field === "event") {
      this.event = value;
    } else if (field === "id") {
      if (!value.includes("\u0000")) {
        this.id = value;
        this.lastEventId = value;
      }
    } else if (field === "retry") {
      if (/^\d+$/.test(value)) {
        const ms = Number.parseInt(value, 10);
        if (Number.isFinite(ms)) {
          this.retry = ms;
          this.lastRetry = ms;
        }
      }
    }
    return null;
  }

  dispatch() {
    if (this.data.length === 0) {
      this.event = "";
      this.retry = null;
      return null;
    }
    const frame = {
      event: this.event || "message",
      data: this.data.join("\n"),
      id: this.id || "",
      retry: this.retry,
    };
    this.data = [];
    this.event = "";
    this.id = "";
    this.retry = null;
    return frame;
  }
}

export function parseStreamEvent(frame) {
  if (!frame || typeof frame.data !== "string") return null;
  let payload;
  try {
    payload = JSON.parse(frame.data);
  } catch {
    return null;
  }
  if (!payload || typeof payload !== "object") return null;
  const eventName = frame.event && frame.event !== "message" ? frame.event : "";
  const type = payload.type || eventName || "message";
  const id = payload.id !== undefined && payload.id !== null ? payload.id : frame.id || null;
  return {
    id,
    type,
    ts: typeof payload.ts === "string" ? payload.ts : "",
    data: payload.data !== undefined ? payload.data : payload,
    event: eventName,
    envelope: payload,
  };
}

// Fetch-based SSE client. It never opens duplicate connections and exposes
// connected | reconnecting | offline through onState. When the runtime cannot
// stream a response body it reports offline/unsupported so the caller keeps
// its periodic polling fallback.
export function createEventStreamClient({
  base = "/api/stream",
  topics = SSE_TOPICS,
  getToken = () => "",
  getLocale = () => "es",
  fetchImpl = (...args) => fetch(...args),
  setTimeoutImpl = (fn, ms) => setTimeout(fn, ms),
  clearTimeoutImpl = (id) => clearTimeout(id),
  random = Math.random,
  onState = () => {},
  onEvent = () => {},
  onUnauthorized = () => {},
  onUnsupported = () => {},
  baseDelayMs = 1000,
  maxDelayMs = 30000,
  jitter = 0.2,
} = {}) {
  let state = "offline";
  let lastEventId = "";
  let attempt = 0;
  let stopped = true;
  let controller = null;
  let timer = null;
  let generation = 0;
  let unsupported = false;
  let activeTopics = topics;

  function setState(next) {
    if (state === next) return;
    state = next;
    onState(next);
  }

  function handleFrames(frames) {
    for (const frame of frames) {
      const parsed = parseStreamEvent(frame);
      if (!parsed) continue;
      const type = parsed.type || frame.event || "message";
      if (type !== "ready") {
        if (parsed.id !== null && parsed.id !== undefined && String(parsed.id) !== "") {
          lastEventId = String(parsed.id);
        } else if (frame.id) {
          lastEventId = String(frame.id);
        }
      }
      if (!eventMatchesTopics(type, activeTopics)) continue;
      onEvent(parsed);
    }
  }

  function scheduleReconnect() {
    if (stopped) return;
    if (unsupported) {
      setState("offline");
      return;
    }
    setState("reconnecting");
    const delay = reconnectDelay(attempt++, {
      baseMs: baseDelayMs,
      maxMs: maxDelayMs,
      jitter,
      random,
    });
    if (timer !== null) clearTimeoutImpl(timer);
    timer = setTimeoutImpl(() => {
      timer = null;
      void connectOnce();
    }, delay);
  }

  async function connectOnce() {
    if (stopped || controller) return;
    const gen = ++generation;
    const abort = new AbortController();
    controller = abort;
    const url = buildStreamUrl({ base, topics: activeTopics, lastEventId });
    const headers = buildStreamHeaders({
      token: getToken(),
      locale: getLocale(),
      lastEventId,
    });
    try {
      const res = await fetchImpl(url, {
        method: "GET",
        headers,
        signal: abort.signal,
        credentials: "same-origin",
        cache: "no-store",
      });
      if (gen !== generation || stopped) {
        try {
          res?.body?.cancel?.();
        } catch {
          /* ignore */
        }
        if (controller === abort) controller = null;
        return;
      }
      if (res.status === 401) {
        if (controller === abort) controller = null;
        setState("offline");
        onUnauthorized();
        return;
      }
      if (!res.ok) {
        if (controller === abort) controller = null;
        scheduleReconnect();
        return;
      }
      const reader = res.body && typeof res.body.getReader === "function" ? res.body.getReader() : null;
      if (!reader || typeof TextDecoder === "undefined") {
        unsupported = true;
        if (controller === abort) controller = null;
        try {
          res?.body?.cancel?.();
        } catch {
          /* ignore */
        }
        setState("offline");
        onUnsupported();
        return;
      }
      const parser = new SSEParser();
      const decoder = new TextDecoder("utf-8");
      setState("connected");
      attempt = 0;
      while (!stopped && gen === generation) {
        const chunk = await reader.read();
        if (gen !== generation || stopped) return;
        if (chunk.done) break;
        const text =
          typeof chunk.value === "string"
            ? chunk.value
            : decoder.decode(chunk.value, { stream: true });
        if (text) handleFrames(parser.push(text));
      }
      if (stopped || gen !== generation) return;
      const tail = decoder.decode();
      if (tail) handleFrames(parser.push(tail));
      handleFrames(parser.flush());
      if (controller === abort) controller = null;
      scheduleReconnect();
    } catch (err) {
      if (gen !== generation || stopped) return;
      if (controller === abort) controller = null;
      if (err && err.name === "AbortError") return;
      scheduleReconnect();
    }
  }

  function start() {
    if (!stopped) return;
    stopped = false;
    unsupported = false;
    attempt = 0;
    setState("reconnecting");
    void connectOnce();
  }

  function stop() {
    stopped = true;
    generation++;
    if (timer !== null) {
      clearTimeoutImpl(timer);
      timer = null;
    }
    if (controller) {
      const current = controller;
      controller = null;
      try {
        current.abort();
      } catch {
        /* ignore */
      }
    }
    setState("offline");
  }

  return { start, stop };
}
