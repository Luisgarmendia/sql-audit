import { clearToken, getToken } from "./auth.svelte.js";

export const EXPIRED_MESSAGE = "Session expired or token rejected";

export class ApiError extends Error {
  constructor(message, status) {
    super(message);
    this.name = "ApiError";
    this.status = status;
  }
}

// `token` overrides the stored token (used by the login screen to validate a
// candidate token); a 401 then does not sign the user out, it just throws.
export async function apiJSON(path, { signal, token } = {}) {
  const override = token !== undefined;
  const res = await fetch(path, {
    headers: { Accept: "application/json", Authorization: "Bearer " + (override ? token : getToken()) },
    signal,
  });
  let body = null;
  try {
    body = await res.json();
  } catch {
    body = null;
  }
  if (res.status === 401 && !override) clearToken(EXPIRED_MESSAGE);
  if (!res.ok) {
    const msg = body && body.error ? body.error : "request failed with status " + res.status;
    throw new ApiError(msg, res.status);
  }
  return body;
}
