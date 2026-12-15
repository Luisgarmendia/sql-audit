const KEY = "sqlaudit.token";

function read() {
  try {
    return window.sessionStorage.getItem(KEY) || "";
  } catch {
    return "";
  }
}

export const auth = $state({ token: read(), notice: "" });

export function getToken() {
  return auth.token;
}

export function setToken(token) {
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
  try {
    window.sessionStorage.removeItem(KEY);
  } catch {
    /* ignore */
  }
}
