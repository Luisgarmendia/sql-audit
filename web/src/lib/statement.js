// Helpers for the captured SQL statement shown in the event detail.
// The API truncates the text to a byte budget and appends this exact marker.

export const STATEMENT_TRUNCATION_MARKER = " [truncated]";

// statementInfo returns null when there is nothing to show, otherwise the text
// unchanged plus whether the API cut it. The marker stays in text so the view
// never hides part of what the server sent.
export function statementInfo(value) {
  if (typeof value !== "string" || value === "") return null;
  return { text: value, truncated: value.endsWith(STATEMENT_TRUNCATION_MARKER) };
}
