// Pure helpers for the dashboard's additive insight fields. The API may omit
// any of them (older control plane), so callers must never assume an array.

// safeList returns only the object entries of an array-like API field.
export function safeList(value) {
  if (!Array.isArray(value)) return [];
  return value.filter((item) => item && typeof item === "object" && !Array.isArray(item));
}

// deltaInfo compares a counter with its value in the previous window.
// state is "neutral" when there is nothing to compare against (previous is
// null, missing, not finite or zero), "up"/"down" otherwise and "flat" when the
// rounded percentage is exactly zero. pct is the rounded absolute percentage.
export function deltaInfo(current, previous) {
  const now = Number.isFinite(current) ? current : 0;
  if (!Number.isFinite(previous) || previous === 0) return { state: "neutral", pct: null };
  const pct = Math.round(((now - previous) / previous) * 100);
  if (pct === 0) return { state: "flat", pct: 0 };
  return { state: pct > 0 ? "up" : "down", pct: Math.abs(pct) };
}
