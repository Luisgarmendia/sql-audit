export const errorState = $state({ message: "" });

export function reportError(context, err) {
  if (err?.name === "AbortError") return;
  const detail = err instanceof Error ? err.message : String(err);
  errorState.message = context + ": " + detail;
  console.error(context, err);
}

export function clearError() {
  errorState.message = "";
}
