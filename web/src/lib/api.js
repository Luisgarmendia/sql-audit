export async function apiJSON(path, { signal } = {}) {
  const res = await fetch(path, {
    headers: { Accept: "application/json" },
    signal,
  });
  let body = null;
  try {
    body = await res.json();
  } catch {
    body = null;
  }
  if (!res.ok) {
    const msg = body && body.error ? body.error : "request failed with status " + res.status;
    throw new Error(msg);
  }
  return body;
}
