// The platform time zone (Settings, GET/PUT /api/settings/timezone). This module
// owns it; format.js is the one path that turns instants into text with it.
import { apiJSON } from "./api.js";

const PATH = "/api/settings/timezone";

// status: "loading" until the first answer, then "ready", "unsupported" (an
// older server, 404) or "unknown" (the read failed; the next refresh retries).
// `zone` is "" unless ready.
export const platformZone = $state({ zone: "", status: "loading" });

// Only the answer of the latest request counts.
let seq = 0;

function apply(data) {
  platformZone.zone = data?.timezone || "";
  platformZone.status = platformZone.zone ? "ready" : "unknown";
}

export async function loadPlatformZone() {
  const mine = ++seq;
  try {
    const data = await apiJSON(PATH);
    if (mine === seq) apply(data);
  } catch (err) {
    // 401 signs out; the next sign-in reads the zone again.
    if (mine !== seq || err?.status === 401) return;
    if (err?.status === 404) {
      platformZone.zone = "";
      platformZone.status = "unsupported";
    } else if (platformZone.status !== "ready") {
      platformZone.status = "unknown";
    }
  }
}

export async function savePlatformZone(name) {
  const data = await apiJSON(PATH, { method: "PUT", body: { timezone: name } });
  // A read sent before the save may still answer with the previous zone.
  seq++;
  apply(data);
}

// Entries of GET /api/timezones whose name holds the query; spaces match "_".
export function filterZones(zones, query) {
  const needle = String(query ?? "").trim().toLowerCase().replaceAll(" ", "_");
  return needle ? zones.filter((zone) => zone.name.toLowerCase().includes(needle)) : zones;
}

export function offsetLabel(seconds) {
  const minutes = Math.floor(Math.abs(seconds) / 60);
  const two = (value) => String(value).padStart(2, "0");
  return "UTC" + (seconds < 0 ? "-" : "+") + two(Math.floor(minutes / 60)) + ":" + two(minutes % 60);
}
