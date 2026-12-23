import test from "node:test";
import assert from "node:assert/strict";

// api.js imports the .svelte.js stores; outside the compiler the rune is identity.
globalThis.$state = (value) => value;

const { downloadBlob, saveReport } = await import(new URL("../src/lib/api.js", import.meta.url));

const BLOB = new Blob(["%PDF"]);
const NAME = "risk-2024-05-01-2024-05-10.pdf";
const failure = (name) => Object.assign(new Error(name), { name });

// Fake DOM: records anchor downloads and the order of observable calls.
function browser(t, picker) {
  const log = [];
  const downloads = [];
  globalThis.window = picker ? { showSaveFilePicker: (options) => (log.push("pick"), picker(options)) } : {};
  globalThis.document = {
    body: { appendChild() {} },
    createElement: () => ({
      click() {
        downloads.push(this.download);
      },
      remove() {},
    }),
  };
  t.mock.method(URL, "createObjectURL", () => "blob:x");
  t.mock.method(URL, "revokeObjectURL", () => {});
  t.mock.timers.enable({ apis: ["setTimeout"] });
  t.after(() => {
    delete globalThis.window;
    delete globalThis.document;
  });
  const fetchBlob = async () => (log.push("fetch"), BLOB);
  return { log, downloads, fetchBlob };
}

function fileHandle({ size = 0, writeError } = {}) {
  const calls = { written: [], closed: 0, aborted: 0, removed: 0 };
  const handle = {
    name: "chosen.pdf",
    getFile: async () => ({ size }),
    remove: async () => void calls.removed++,
    createWritable: async () => ({
      write: async (blob) => {
        if (writeError) throw writeError;
        calls.written.push(blob);
      },
      close: async () => void calls.closed++,
      abort: async () => void calls.aborted++,
    }),
  };
  return { handle, calls };
}

for (const name of ["SecurityError", "NotAllowedError"]) {
  test("downloadBlob falls back to a download on " + name, async (t) => {
    const b = browser(t, async () => {
      throw failure(name);
    });
    assert.deepEqual(await downloadBlob(NAME, BLOB), { filename: NAME });
    assert.deepEqual(b.downloads, [NAME]);
  });
}

test("downloadBlob does not download when the user cancels", async (t) => {
  const b = browser(t, async () => {
    throw failure("AbortError");
  });
  assert.equal(await downloadBlob(NAME, BLOB), null);
  assert.deepEqual(b.downloads, []);
});

test("downloadBlob writes the picked file and surfaces write errors", async (t) => {
  const ok = fileHandle();
  const bad = fileHandle({ writeError: new Error("disk full") });
  const handles = [ok.handle, bad.handle];
  const b = browser(t, async () => handles.shift());
  assert.deepEqual(await downloadBlob(NAME, BLOB), { filename: "chosen.pdf" });
  assert.deepEqual(ok.calls.written, [BLOB]);
  await assert.rejects(downloadBlob(NAME, BLOB), /disk full/);
  assert.equal(bad.calls.aborted, 1);
  assert.deepEqual(b.downloads, []);
});

for (const [format, mime] of [["pdf", "application/pdf"], ["csv", "text/csv"]]) {
  test("saveReport opens the " + format + " picker before fetching, then writes", async (t) => {
    const file = fileHandle();
    let options;
    const b = browser(t, async (given) => ((options = given), file.handle));
    const pending = saveReport("r." + format, format, b.fetchBlob);
    assert.equal(b.log[0], "pick", "picker must open synchronously within the click");
    assert.deepEqual(await pending, { filename: "chosen.pdf", downloaded: false });
    assert.deepEqual(b.log, ["pick", "fetch"]);
    assert.equal(options.suggestedName, "r." + format);
    assert.deepEqual(options.types.map((type) => type.accept), [{ [mime]: ["." + format] }]);
    assert.deepEqual(file.calls.written, [BLOB]);
    assert.equal(file.calls.closed, 1);
    assert.deepEqual(b.downloads, []);
  });
}

test("saveReport does not fetch when the user cancels", async (t) => {
  const b = browser(t, async () => {
    throw failure("AbortError");
  });
  assert.equal(await saveReport(NAME, "pdf", b.fetchBlob), null);
  assert.deepEqual(b.log, ["pick"]);
  assert.deepEqual(b.downloads, []);
});

for (const [label, picker] of [
  ["is unavailable", null],
  [
    "is refused",
    async () => {
      throw failure("SecurityError");
    },
  ],
]) {
  test("saveReport downloads when the picker " + label, async (t) => {
    const b = browser(t, picker);
    assert.deepEqual(await saveReport(NAME, "pdf", b.fetchBlob), { filename: NAME, downloaded: true });
    assert.deepEqual(b.downloads, [NAME]);
    assert.equal(b.log.filter((entry) => entry === "fetch").length, 1);
  });
}

for (const [size, removed] of [[0, 1], [12, 0]]) {
  test("saveReport fetch failure with a " + size + " byte file rethrows", async (t) => {
    const file = fileHandle({ size });
    browser(t, async () => file.handle);
    const error = new Error("server said no");
    const fetchBlob = async () => {
      throw error;
    };
    await assert.rejects(saveReport(NAME, "pdf", fetchBlob), (got) => got === error);
    assert.equal(file.calls.removed, removed);
    assert.deepEqual(file.calls.written, []);
  });
}

test("saveReport keeps the fetch error when placeholder cleanup fails", async (t) => {
  const file = fileHandle();
  file.handle.getFile = async () => {
    throw failure("NotFoundError");
  };
  browser(t, async () => file.handle);
  await assert.rejects(
    saveReport(NAME, "pdf", async () => {
      throw new Error("server said no");
    }),
    /server said no/
  );
});

test("saveReport aborts the writable and throws on a write failure", async (t) => {
  const file = fileHandle({ writeError: new Error("disk full") });
  const b = browser(t, async () => file.handle);
  await assert.rejects(saveReport(NAME, "pdf", b.fetchBlob), /disk full/);
  assert.equal(file.calls.aborted, 1);
  assert.deepEqual(b.downloads, []);
});
