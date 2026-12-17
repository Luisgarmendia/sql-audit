const KEY = "sqlaudit.token";

function read() {
  try {
    return window.sessionStorage.getItem(KEY) || "";
  } catch {
    return "";
  }
}

// `role` is "admin" | "viewer" once GET /api/auth/me answered; `ready` flips
// after that call settles so the console never renders with an unknown role.
export const auth = $state({
  token: read(),
  notice: "",
  user: null,
  role: "",
  method: "",
  expiresAt: "",
  ready: false,
});

export function getToken() {
  return auth.token;
}

function resetIdentity() {
  auth.user = null;
  auth.role = "";
  auth.method = "";
  auth.expiresAt = "";
  auth.ready = false;
}

// The session token (directory login) and the admin token live in the same
// place; both are sent as `Authorization: Bearer`.
export function setToken(token) {
  resetIdentity();
  auth.token = token;
  auth.notice = "";
  try {
    window.sessionStorage.setItem(KEY, token);
  } catch {
    /* sessionStorage unavailable: token is kept in memory only */
  }
}

export function clearToken(notice = "") {
  auth.token = "";
  auth.notice = notice;
  resetIdentity();
  try {
    window.sessionStorage.removeItem(KEY);
  } catch {
    /* ignore */
  }
}

export function setIdentity(me) {
  auth.user = me?.user ?? null;
  auth.role = me?.user?.role === "viewer" ? "viewer" : "admin";
  auth.method = me?.method ?? "";
  auth.expiresAt = me?.expires_at ?? "";
  auth.ready = true;
}

export function isViewer() {
  return auth.role === "viewer";
}
