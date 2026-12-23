import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

// A host zone behind UTC: a calendar date read as an instant would show the day before.
process.env.TZ = "Pacific/Honolulu";

// i18n, auth and the update state hold reactive state.
globalThis.$state = (value) => value;

const lib = new URL("../src/lib/", import.meta.url);
const load = (name) => import(new URL(name, lib));

// Server-renders a component with the installed Svelte, so the tests read the
// real markup. Nested components are compiled the same way.
const modules = new Map();
async function moduleURL(file) {
  if (!modules.has(file.href)) {
    const { compile } = await import("svelte/compiler");
    let { code } = compile(readFileSync(file, "utf8"), { generate: "server" }).js;
    for (const [match, spec] of [...code.matchAll(/(?:from|import) ['"]([^'"]+)['"]/g)]) {
      const url = !spec.startsWith(".")
        ? import.meta.resolve(spec)
        : spec.endsWith(".svelte")
          ? await moduleURL(new URL(spec, file))
          : new URL(spec, file).href;
      code = code.replace(match, () => match.replace(spec, () => url));
    }
    modules.set(file.href, "data:text/javascript," + encodeURIComponent(code));
  }
  return modules.get(file.href);
}

async function renderComponent(name, props = {}) {
  const { render } = await import("svelte/server");
  const { default: component } = await import(await moduleURL(new URL(name, lib)));
  return render(component, { props }).body.replace(/<!--.*?-->/g, "");
}

const newer = {
  version: "0.1.44",
  date: "2026-05-09",
  groups: [
    { title: "Mejoras", items: ["Texto con **negrita** y `código`."] },
    { title: "Sorpresas", items: ["<img src=x onerror=alert(1)> **<script>alert(2)</script>**"] },
  ],
};
const older = {
  version: "0.1.43",
  date: "2026-05-01",
  groups: [
    { title: "Correcciones", items: ["Un arreglo."] },
    { title: "Antes de actualizar", items: ["Haga una **copia**."] },
  ],
};
const installed = { version: "0.1.42", date: "2026-04-01", groups: [{ title: "Novedades", items: ["Informes."] }] };

test("marks become typed segments and everything else stays text", async () => {
  const { parseMarks } = await load("releaseNotes.js");

  assert.deepEqual(parseMarks("Texto con **negrita** y `código`."), [
    { type: "text", text: "Texto con " },
    { type: "strong", text: "negrita" },
    { type: "text", text: " y " },
    { type: "code", text: "código" },
    { type: "text", text: "." },
  ]);
  assert.deepEqual(parseMarks("`a ** b` y **x*y**"), [
    { type: "code", text: "a ** b" },
    { type: "text", text: " y " },
    { type: "strong", text: "x*y" },
  ]);
  assert.deepEqual(parseMarks("sin cerrar ** ni ` <b>x</b>"), [{ type: "text", text: "sin cerrar ** ni ` <b>x</b>" }]);
});

test("warnings of every version are pulled out, keeping their version and order", async () => {
  const { splitWarnings } = await load("releaseNotes.js");
  const newest = { ...newer, groups: [...newer.groups, { title: "Antes de actualizar", items: ["Primero."] }] };
  const { warnings, releases } = splitWarnings([newest, older]);

  assert.deepEqual(warnings, [
    { version: "0.1.44", items: ["Primero."] },
    { version: "0.1.43", items: ["Haga una **copia**."] },
  ]);
  assert.deepEqual(
    releases.map((r) => [r.version, r.groups.map((g) => g.title)]),
    [
      ["0.1.44", ["Mejoras", "Sorpresas"]],
      ["0.1.43", ["Correcciones"]],
    ]
  );
});

test("the panel shows warnings first, every version newest first and no markup from the notes", async () => {
  const html = await renderComponent("ReleaseNotes.svelte", {
    title: "Antes de actualizar el servidor",
    releases: [newer, older],
    onClose: () => {},
  });

  assert.match(html, /role="dialog"/);
  assert.match(html, /aria-modal="true"/);
  const order = ["notes-warning", "<strong>copia</strong>", ">v0.1.44 <span", "Mejoras", "Sorpresas", ">v0.1.43 <span", "Un arreglo."];
  const at = order.map((part) => html.indexOf(part));
  assert.ok(at.every((pos) => pos >= 0), "missing part: " + at);
  assert.deepEqual(at, [...at].sort((a, b) => a - b));
  assert.equal(html.split("<strong>copia</strong>").length, 2, "a warning is listed once");

  assert.match(html, /Texto con <strong>negrita<\/strong> y <code[^>]*>código<\/code>\./);
  assert.ok(!html.includes("<img"), "markup in an item must stay text");
  assert.ok(!html.includes("<script"), "script-like text must stay text");
  assert.match(html, /&lt;img src=x onerror=alert\(1\)>/);
  assert.match(html, /<strong>&lt;script>alert\(2\)&lt;\/script><\/strong>/);

  // Calendar days exactly as published.
  assert.match(html, />2026-05-09</);
  assert.match(html, />2026-05-01</);
});

test("without warnings there is no warning block", async () => {
  const html = await renderComponent("ReleaseNotes.svelte", { title: "x", releases: [installed] });
  assert.ok(!html.includes("notes-warning"));
  assert.match(html, /Informes\./);
});

test("the update notice offers the notes only when newer versions publish them", async () => {
  const { updateState } = await load("updateState.svelte.js");
  const { setLocale } = await load("i18n.svelte.js");
  const base = { current_version: "0.1.42", latest_version: "0.1.44", update_available: true };
  const notice = async (info) => {
    updateState.info = info;
    return renderComponent("UpdateNotice.svelte");
  };

  setLocale("es");
  assert.match(await notice({ ...base, notes: [newer, older] }), /Ver novedades/);
  setLocale("en");
  assert.match(await notice({ ...base, notes: [newer] }), /See what's new/);
  setLocale("es");
  for (const info of [null, base, { ...base, notes: [] }, { ...base, notes: [], current_notes: installed }]) {
    const html = await notice(info);
    assert.ok(!html.includes("Ver novedades"), JSON.stringify(info));
    // The previous controls are still there.
    assert.match(html, /Buscar actualización/);
    if (info) assert.match(html, /Descargar instalador/);
  }
});

test("the version number in settings is a control only when the installed version has notes", async () => {
  const { updateState } = await load("updateState.svelte.js");
  const settings = async (info) => {
    updateState.info = info;
    return renderComponent("SettingsView.svelte");
  };

  assert.match(
    await settings({ current_version: "0.1.42", current_notes: installed }),
    /<button[^>]*aria-haspopup="dialog"[^>]*>v0\.1\.42<\/button>/
  );
  for (const info of [{ current_version: "0.1.42" }, { current_version: "0.1.42", notes: [newer] }]) {
    assert.match(await settings(info), /<dd[^>]*>v0\.1\.42<\/dd>/);
  }
  assert.match(await settings(null), /<dd[^>]*>—<\/dd>/);
});
