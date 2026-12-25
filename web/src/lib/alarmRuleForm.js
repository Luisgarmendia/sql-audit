// Alarm rule form helpers: load a stored rule into editable state and build
// the create (POST) or update (PUT) request body.

import { composeAlarmFilter, rowsFromFilter } from "./alarmFilter.js";
import { conditionBodyFromForm, conditionFormFromRule, conditionPreviewFromForm } from "./ruleConditions.js";

const DEFAULT_THRESHOLD = "5";
const DEFAULT_WINDOW_MIN = "10";
const DEFAULT_CHANNEL = "log";

function text(value, fallback = "") {
  return typeof value === "string" ? value : fallback;
}

// Form state for editing: filter rows (with the keys the editor cannot show
// preserved) plus every scalar field of the rule.
export function formStateFromRule(rule, nextId = () => "") {
  const source = rule && typeof rule === "object" ? rule : {};
  const { rows, preserved } = rowsFromFilter(source.filter, nextId);
  const threshold = Number(source.threshold);
  const windowSeconds = Number(source.window_seconds);
  const silence = Number(source.silence_minutes);
  return {
    name: text(source.name),
    rows,
    preserved,
    conditions: conditionFormFromRule(source),
    groupBy: Array.isArray(source.group_by)
      ? source.group_by.filter((item) => typeof item === "string")
      : [],
    threshold: Number.isFinite(threshold) ? String(threshold) : DEFAULT_THRESHOLD,
    windowMin:
      Number.isFinite(windowSeconds) && windowSeconds > 0
        ? String(windowSeconds / 60)
        : DEFAULT_WINDOW_MIN,
    silence: Number.isInteger(silence) && silence >= 0 ? silence : 0,
    // Legacy fields are kept for display only; they are never sent back.
    channel: text(source.notify_channel, DEFAULT_CHANNEL) || DEFAULT_CHANNEL,
    target: text(source.notify_target),
    channelIds: Array.isArray(source.channels)
      ? source.channels.map((item) => item?.id).filter((id) => typeof id === "string" && id)
      : [],
    enabled: source.enabled !== false,
  };
}

function baseBody(state) {
  const form = state && typeof state === "object" ? state : {};
  return {
    name: String(form.name ?? "").trim(),
    filter: composeAlarmFilter(form.rows, form.preserved),
    group_by: Array.isArray(form.groupBy) ? [...form.groupBy] : [],
    threshold: Number(form.threshold),
    window_seconds: Math.round(Number(form.windowMin) * 60),
    silence_minutes: Number(form.silence),
    channel_ids: [...new Set((Array.isArray(form.channelIds) ? form.channelIds : []).filter(Boolean))],
  };
}

// Body shared by the create and update endpoints.
export function ruleBodyFromForm(state) {
  return { ...baseBody(state), ...conditionPreviewFromForm(state?.conditions) };
}

// The update endpoint also accepts the enabled flag and null for removed
// conditions; create does not.
export function ruleUpdateBodyFromForm(state) {
  return {
    ...baseBody(state),
    ...conditionBodyFromForm(state?.conditions),
    enabled: state?.enabled !== false,
  };
}
