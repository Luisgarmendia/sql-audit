export const errorState = $state({ message: "", source: "", retry: null });

export function reportError(context, err, options = {}) {
  if (err?.name === "AbortError") return;
  const detail = err instanceof Error ? err.message : String(err);
  errorState.message = context + ": " + detail;
  errorState.source = options.source || "page";
  errorState.retry = typeof options.retry === "function" ? options.retry : null;
  console.error(context, err);
}

export function clearError(source) {
  if (source && errorState.source !== source) return;
  errorState.message = "";
  errorState.source = "";
  errorState.retry = null;
}
