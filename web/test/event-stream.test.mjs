import test from "node:test";
import assert from "node:assert/strict";

const E = await import(new URL("../src/lib/eventStream.js", import.meta.url));

const wait = () => new Promise((resolve) => setTimeout(resolve, 0));

function streamResponse(chunks) {
  const encoder = new TextEncoder();
  let index = 0;
  return {
    status: 200,
    ok: true,
    body: {
      getReader() {
        return {
          async read() {
            if (index >= chunks.length) return { done: true, value: undefined };
            return { done: false, value: encoder.encode(chunks[index++]) };
          },
        };
      },
      cancel() {},
    },
  };
}

test("SSE parser handles chunk boundaries, CRLF and multi-line data", () => {
  const parser = new E.SSEParser();
  assert.deepEqual(parser.push("event: ready\r\ndata: {\"id\":1}\r"), []);
  const frames = parser.push("\n\r\n");
  assert.equal(frames.length, 1);
  assert.equal(frames[0].event, "ready");
  assert.equal(frames[0].data, '{"id":1}');

  const multi = new E.SSEParser();
  const combined = multi.push("data: {\"a\":\ndata: 1}\n\n");
  assert.equal(combined.length, 1);
  assert.equal(combined[0].data, '{"a":\n1}');
  assert.equal(multi.push("data: one\n\ndata: two\n\n").length, 2);
});

test("SSE parser ignores comments and heartbeats and keeps id/event/retry fields", () => {
  const parser = new E.SSEParser();
  assert.deepEqual(parser.push(": ping\n\n"), []);
  const frames = parser.push(
    "retry: 3000\nid: 7\nevent: incident.opened\ndata: {\"id\":7}\n\n: ping\n\n"
  );
  assert.equal(frames.length, 1);
  assert.equal(frames[0].event, "incident.opened");
  assert.equal(frames[0].id, "7");
  assert.equal(frames[0].retry, 3000);
  assert.equal(frames[0].data, '{"id":7}');
  assert.equal(parser.lastEventId, "7");
  assert.equal(parser.lastRetry, 3000);
});

test("SSE parser flushes an unterminated final frame", () => {
  const parser = new E.SSEParser();
  assert.deepEqual(parser.push("event: resync\ndata: {\"reason\":\"slow_consumer\"}\n"), []);
  const frames = parser.flush();
  assert.equal(frames.length, 1);
  assert.equal(frames[0].event, "resync");
  assert.equal(frames[0].data, '{"reason":"slow_consumer"}');
});

test("reconnect backoff grows from 1s to 30s plus jitter", () => {
  assert.equal(E.reconnectDelay(0, { random: () => 0 }), 1000);
  assert.equal(E.reconnectDelay(1, { random: () => 0 }), 2000);
  assert.equal(E.reconnectDelay(2, { random: () => 0 }), 4000);
  assert.equal(E.reconnectDelay(5, { random: () => 0 }), 30000);
  assert.equal(E.reconnectDelay(99, { random: () => 0 }), 30000);
  assert.equal(E.reconnectDelay(0, { random: () => 1 }), 1200);
  assert.equal(E.reconnectDelay(5, { random: () => 1 }), 36000);
});

test("events map to topics and respect the topic filter, with resync always delivered", () => {
  assert.equal(E.topicForEvent("audit.events"), "audit");
  assert.equal(E.topicForEvent("incident.opened"), "alarms");
  assert.equal(E.topicForEvent("incident.closed"), "alarms");
  assert.equal(E.topicForEvent("agent.status"), "agents");
  assert.equal(E.topicForEvent("backup.failed"), "backups");
  assert.equal(E.topicForEvent("report.generated"), "reports");
  assert.equal(E.topicForEvent("archive.updated"), "archive");
  assert.equal(E.topicForEvent("integrity.seal_created"), "integrity");
  assert.equal(E.topicForEvent("settings.changed"), "settings");
  assert.equal(E.topicForEvent("security.changed"), "security");
  assert.equal(E.topicForEvent("resync"), null);
  assert.equal(E.eventMatchesTopics("incident.opened", ["alarms"]), true);
  assert.equal(E.eventMatchesTopics("incident.opened", ["audit"]), false);
  assert.equal(E.eventMatchesTopics("resync", ["audit"]), true);
  assert.equal(E.eventMatchesTopics("audit.events", []), true);
});

test("stream URL and headers carry topics, Last-Event-ID and bearer auth", () => {
  assert.equal(E.buildStreamUrl({ topics: [] }), "/api/stream");
  assert.equal(E.buildStreamUrl({ topics: ["audit", "alarms"] }), "/api/stream?topics=audit,alarms");
  assert.equal(
    E.buildStreamUrl({ topics: ["alarms", "audit"], lastEventId: "42" }),
    "/api/stream?topics=alarms,audit&last_event_id=42"
  );
  assert.equal(
    E.buildStreamUrl({ base: "/api/stream?x=1", topics: ["backups"], lastEventId: "9" }),
    "/api/stream?x=1&topics=backups&last_event_id=9"
  );
  assert.deepEqual(E.buildStreamHeaders({ token: "tok", locale: "es", lastEventId: "42" }), {
    Accept: "text/event-stream",
    "Accept-Language": "es",
    Authorization: "Bearer tok",
    "Last-Event-ID": "42",
  });
  const withoutId = E.buildStreamHeaders({ token: "tok", locale: "en" });
  assert.equal(Object.hasOwn(withoutId, "Last-Event-ID"), false);
  assert.equal(withoutId["Accept-Language"], "en");
  assert.equal(withoutId.Authorization, "Bearer tok");
});

test("SSE frames decode the JSON envelope and skip malformed data", () => {
  const event = E.parseStreamEvent({
    event: "incident.opened",
    data: '{"id":12,"type":"incident.opened","ts":"2026-01-01T00:00:00Z","data":{"incident_id":"i1"}}',
    id: "12",
  });
  assert.equal(event.id, 12);
  assert.equal(event.type, "incident.opened");
  assert.equal(event.ts, "2026-01-01T00:00:00Z");
  assert.deepEqual(event.data, { incident_id: "i1" });

  const ready = E.parseStreamEvent({ event: "ready", data: '{"id":5,"ts":"2026-01-01T00:00:00Z"}', id: "5" });
  assert.equal(ready.type, "ready");
  assert.equal(ready.id, 5);
  assert.equal(E.parseStreamEvent({ event: "x", data: "not json" }), null);
});

test("stream client sends Last-Event-ID on reconnect, skips ready advancement and falls back offline", async () => {
  const calls = [];
  const states = [];
  const events = [];
  const scheduled = [];
  let first = true;
  const fetchImpl = async (url, init) => {
    calls.push({ url, init });
    if (first) {
      first = false;
      return streamResponse([
        'event: ready\ndata: {"id":3,"ts":"2026-01-01T00:00:00Z"}\n\nid: 7\nevent: incident.opened\n',
        'data: {"id":7,"type":"incident.opened","ts":"2026-01-01T00:00:00Z","data":{"incident_id":"inc1"}}\n\n',
      ]);
    }
    return new Promise(() => {});
  };
  const client = E.createEventStreamClient({
    topics: ["alarms"],
    fetchImpl,
    getToken: () => "tok",
    getLocale: () => "es",
    onState: (state) => states.push(state),
    onEvent: (event) => events.push(event),
    random: () => 0,
    setTimeoutImpl: (fn, ms) => {
      scheduled.push({ fn, ms });
      return scheduled.length;
    },
    clearTimeoutImpl: () => {},
  });
  client.start();
  await wait();
  await wait();
  assert.deepEqual(events.map((event) => event.type), ["ready", "incident.opened"]);
  assert.equal(calls[0].url, "/api/stream?topics=alarms");
  assert.equal(calls[0].init.headers.Authorization, "Bearer tok");
  assert.equal(calls[0].init.credentials, "same-origin");
  assert.equal(Object.hasOwn(calls[0].init.headers, "Last-Event-ID"), false);
  assert.ok(states.includes("reconnecting"));
  assert.ok(states.includes("connected"));
  assert.equal(scheduled.length, 1);
  assert.equal(scheduled[0].ms, 1000);
  scheduled[0].fn();
  await wait();
  await wait();
  assert.equal(calls.length, 2);
  assert.equal(calls[1].url, "/api/stream?topics=alarms&last_event_id=7");
  assert.equal(calls[1].init.headers["Last-Event-ID"], "7");
  client.stop();

  let unsupported = 0;
  const fallbackStates = [];
  const fallback = E.createEventStreamClient({
    fetchImpl: async () => ({ status: 200, ok: true, body: null }),
    onUnsupported: () => unsupported++,
    onState: (state) => fallbackStates.push(state),
    setTimeoutImpl: () => {
      throw new Error("must not schedule reconnect when streaming is unsupported");
    },
  });
  fallback.start();
  await wait();
  await wait();
  assert.equal(unsupported, 1);
  assert.equal(fallbackStates.at(-1), "offline");
});
