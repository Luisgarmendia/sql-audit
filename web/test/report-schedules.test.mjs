import test from "node:test";
import assert from "node:assert/strict";

const {
  SCHEDULE_KINDS,
  SCHEDULE_RANGES,
  SCHEDULE_CADENCES,
  SCHEDULE_WEEKDAYS,
  SCHEDULE_FORMATS,
  SCHEDULE_NAME_MAX,
  SCHEDULE_CHANNELS_MAX,
  scheduleListPath,
  schedulePath,
  scheduleLatestPath,
  scheduleFormFrom,
  validateScheduleForm,
  schedulePayload,
} = await import(new URL("../src/lib/reportSchedules.js", import.meta.url));

test("schedule constants match the server contract", () => {
  assert.deepEqual(SCHEDULE_KINDS, ["principal", "instance", "risk"]);
  assert.deepEqual(SCHEDULE_RANGES, ["24h", "7d", "30d", "all"]);
  assert.deepEqual(SCHEDULE_CADENCES, ["daily", "weekly"]);
  assert.deepEqual(SCHEDULE_WEEKDAYS, [0, 1, 2, 3, 4, 5, 6]);
  assert.deepEqual(SCHEDULE_FORMATS, ["csv", "pdf"]);
  assert.equal(SCHEDULE_NAME_MAX, 200);
  assert.equal(SCHEDULE_CHANNELS_MAX, 50);
});

test("schedule paths encode ids for CRUD and latest download", () => {
  assert.equal(scheduleListPath(), "/api/report-schedules");
  assert.equal(schedulePath("s/1"), "/api/report-schedules/s%2F1");
  assert.equal(scheduleLatestPath("s/1"), "/api/report-schedules/s%2F1/latest");
});

test("a stored schedule loads into form state and missing fields get safe defaults", () => {
  const state = scheduleFormFrom({
    id: "s1",
    name: "Semanal",
    kind: "instance",
    instance_id: "i1",
    range: "7d",
    cadence: "weekly",
    weekday: 1,
    time_of_day: "08:00",
    format: "pdf",
    channel_ids: ["c1", "c2"],
    enabled: false,
    principal: "",
    preset: "",
  });
  assert.deepEqual(state, {
    name: "Semanal",
    kind: "instance",
    instance_id: "i1",
    principal: "",
    preset: "",
    range: "7d",
    cadence: "weekly",
    weekday: "1",
    time_of_day: "08:00",
    format: "pdf",
    channel_ids: ["c1", "c2"],
    enabled: false,
  });
  assert.deepEqual(scheduleFormFrom(null), {
    name: "",
    kind: "instance",
    instance_id: "",
    principal: "",
    preset: "",
    range: "24h",
    cadence: "daily",
    weekday: "",
    time_of_day: "08:00",
    format: "csv",
    channel_ids: [],
    enabled: true,
  });
});

const valid = {
  name: "Informe",
  kind: "instance",
  instance_id: "i1",
  principal: "",
  preset: "",
  range: "24h",
  cadence: "daily",
  weekday: "",
  time_of_day: "08:00",
  format: "csv",
  channel_ids: ["c1"],
  enabled: true,
};

test("schedule form validation mirrors every server rule", () => {
  assert.deepEqual(validateScheduleForm(valid), { ok: true, errors: {} });
  assert.equal(validateScheduleForm({ ...valid, name: "   " }).errors.name, "schedules.err.nameRequired");
  assert.equal(validateScheduleForm({ ...valid, name: "x".repeat(201) }).errors.name, "schedules.err.nameLong");
  assert.equal(validateScheduleForm({ ...valid, name: "🚀".repeat(200) }).ok, true);
  assert.equal(validateScheduleForm({ ...valid, kind: "other" }).errors.kind, "schedules.err.kind");
  assert.equal(validateScheduleForm({ ...valid, range: "today" }).errors.range, "schedules.err.range");
  assert.equal(validateScheduleForm({ ...valid, cadence: "monthly" }).errors.cadence, "schedules.err.cadence");
  assert.equal(validateScheduleForm({ ...valid, cadence: "weekly", weekday: "" }).errors.weekday, "schedules.err.weekdayRequired");
  assert.equal(validateScheduleForm({ ...valid, cadence: "weekly", weekday: "7" }).errors.weekday, "schedules.err.weekdayRequired");
  assert.equal(validateScheduleForm({ ...valid, cadence: "weekly", weekday: "1" }).ok, true);
  assert.equal(validateScheduleForm({ ...valid, time_of_day: "24:00" }).errors.time_of_day, "schedules.err.time");
  assert.equal(validateScheduleForm({ ...valid, time_of_day: "8:00" }).errors.time_of_day, "schedules.err.time");
  assert.equal(validateScheduleForm({ ...valid, format: "xlsx" }).errors.format, "schedules.err.format");
  const many = Array.from({ length: 51 }, (_, i) => "c" + i);
  assert.equal(validateScheduleForm({ ...valid, channel_ids: many }).errors.channel_ids, "schedules.err.channelsMax");
  assert.equal(validateScheduleForm({ ...valid, channel_ids: ["c1", " "] }).errors.channel_ids, "schedules.err.channelsEmpty");
});

test("schedule payload trims, dedupes channels and only sends kind-specific selectors", () => {
  assert.deepEqual(
    schedulePayload({
      name: "  Nuevo  ",
      kind: "risk",
      instance_id: " i1 ",
      principal: "ignored",
      preset: " xp_cmdshell_use ",
      range: "7d",
      cadence: "weekly",
      weekday: "1",
      time_of_day: " 09:30 ",
      format: "pdf",
      channel_ids: ["c1", " c2 ", "c1", ""],
      enabled: false,
    }),
    {
      name: "Nuevo",
      kind: "risk",
      instance_id: "i1",
      range: "7d",
      cadence: "weekly",
      weekday: 1,
      time_of_day: "09:30",
      format: "pdf",
      channel_ids: ["c1", "c2"],
      enabled: false,
      preset: "xp_cmdshell_use",
    }
  );
  assert.deepEqual(
    schedulePayload({
      name: "Principal",
      kind: "principal",
      instance_id: "",
      principal: " dbo* ",
      preset: "ignored",
      range: "24h",
      cadence: "daily",
      weekday: "3",
      time_of_day: "08:00",
      format: "csv",
      channel_ids: [],
      enabled: true,
    }),
    {
      name: "Principal",
      kind: "principal",
      instance_id: "",
      range: "24h",
      cadence: "daily",
      weekday: null,
      time_of_day: "08:00",
      format: "csv",
      channel_ids: [],
      enabled: true,
      principal: "dbo*",
    }
  );
  const minimal = schedulePayload({ ...valid, cadence: "daily", weekday: "5" });
  assert.equal(minimal.weekday, null);
  assert.equal("principal" in minimal, false);
  assert.equal("preset" in minimal, false);
});
