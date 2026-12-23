import test from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { parse } from "acorn";
import { compile, compileModule } from "svelte/compiler";

// A name nobody declares builds and only fails in the browser. Svelte leaves such
// names as they are in its output, so the compiled code is searched for them.
const BROWSER_GLOBALS = new Set(
  ("AbortController Array Blob Boolean CSS CustomEvent Date Error Event FormData Headers Infinity Intl JSON Map Math " +
    "NaN Number Object Promise RegExp Response Set String Symbol TextDecoder TextEncoder TypeError URL " +
    "URLSearchParams WeakMap WeakSet cancelAnimationFrame clearInterval clearTimeout console " +
    "decodeURIComponent document encodeURIComponent fetch getComputedStyle isNaN localStorage matchMedia " +
    "navigator parseInt queueMicrotask requestAnimationFrame sessionStorage setInterval setTimeout " +
    "structuredClone undefined window HTMLElement HTMLInputElement Node ResizeObserver parseFloat").split(" ")
);

function walk(node, visit, parent = null, key = "") {
  if (Array.isArray(node)) return node.forEach((child) => walk(child, visit, parent, key));
  if (!node || typeof node.type !== "string") return;
  const leave = visit(node, parent, key);
  for (const [childKey, child] of Object.entries(node)) {
    if (child && typeof child === "object") walk(child, visit, node, childKey);
  }
  leave?.();
}

function patternNames(node, names) {
  if (!node) return;
  if (node.type === "Identifier") names.add(node.name);
  else if (node.type === "ObjectPattern") node.properties.forEach((p) => patternNames(p.value ?? p.argument, names));
  else if (node.type === "ArrayPattern") node.elements.forEach((e) => patternNames(e, names));
  else if (node.type === "AssignmentPattern") patternNames(node.left, names);
  else if (node.type === "RestElement") patternNames(node.argument, names);
}

const isFunction = (node) => /Function/.test(node.type);
const opensScope = (node) =>
  isFunction(node) ||
  ["Program", "BlockStatement", "ForStatement", "ForInStatement", "ForOfStatement", "SwitchStatement", "CatchClause", "StaticBlock", "ClassExpression"].includes(node.type);

// Names a scope declares itself; `var` reaches up to its function.
function declared(scope) {
  const names = new Set();
  if (isFunction(scope)) {
    scope.params.forEach((param) => patternNames(param, names));
    if (scope.id) names.add(scope.id.name);
  }
  if (scope.type === "ClassExpression" && scope.id) names.add(scope.id.name);
  if (scope.type === "CatchClause") patternNames(scope.param, names);
  const own = (node) => {
    if (node.type === "VariableDeclaration") node.declarations.forEach((d) => patternNames(d.id, names));
    else if (node.type === "FunctionDeclaration" || node.type === "ClassDeclaration") names.add(node.id?.name);
    else if (node.type === "ImportDeclaration") node.specifiers.forEach((s) => names.add(s.local.name));
    else if (node.type.startsWith("Export") && node.declaration) own(node.declaration);
  };
  const statements =
    scope.type === "SwitchStatement" ? scope.cases.flatMap((c) => c.consequent) : [scope.body ?? []].flat();
  statements.forEach(own);
  if (scope.init) own(scope.init);
  if (scope.left) own(scope.left);
  if (scope.type === "Program" || isFunction(scope)) {
    walk(scope.body, (node) => {
      if (node.type === "VariableDeclaration" && node.kind === "var") own(node);
    });
  }
  return names;
}

function undeclaredNames(code) {
  const program = parse(code, { ecmaVersion: "latest", sourceType: "module" });
  const scopes = [];
  const found = new Set();
  walk(program, (node, parent, key) => {
    if (opensScope(node)) {
      scopes.push(declared(node));
      return () => scopes.pop();
    }
    if (node.type !== "Identifier") return;
    const isName =
      (key === "property" && parent.type === "MemberExpression" && !parent.computed) ||
      (key === "key" && !parent.computed && !parent.shorthand) ||
      ["label", "imported", "exported", "meta"].includes(key) ||
      (key === "property" && parent.type === "MetaProperty");
    if (!isName && !BROWSER_GLOBALS.has(node.name) && !scopes.some((s) => s.has(node.name))) found.add(node.name);
  });
  return [...found];
}

function javascript(file, source) {
  if (file.endsWith(".svelte")) return compile(source, { generate: "client" }).js.code;
  if (file.endsWith(".svelte.js")) return compileModule(source, { generate: "client" }).js.code;
  return source;
}

test("the search finds undeclared names and only those", () => {
  const source = `
    import a from "x";
    export function f({ b, ...c }, [d] = []) { var e; for (const g of d) { try { g.h(a, b, c, e, later); } catch (i) { i(missing); } } }
    const later = { key: 1, [computed]: a };
    label: for (;;) break label;
  `;
  assert.deepEqual(undeclaredNames(source).sort(), ["computed", "missing"]);
  assert.deepEqual(undeclaredNames(javascript("x.svelte", "<script>let ok = 1;</script>{ok} {nope}")), ["nope"]);
});

test("no file in web/src uses a name that nobody declares", () => {
  const root = fileURLToPath(new URL("../src/", import.meta.url));
  const files = readdirSync(root, { recursive: true }).filter((f) => /\.(svelte|js)$/.test(f) && !f.endsWith(".test.js"));
  assert.ok(files.length > 50);
  const bad = {};
  for (const file of files) {
    const names = undeclaredNames(javascript(file, readFileSync(root + file, "utf8")));
    if (names.length) bad[file.replaceAll("\\", "/")] = names;
  }
  assert.deepEqual(bad, {});
});
