import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import vm from "node:vm";
import { fileURLToPath } from "node:url";
import test from "node:test";
import ts from "typescript";
import { createStore } from "zustand/vanilla";

// Only source reads and in-memory IPC/timers. Never invokes Tauri or real file operations.
const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const compiled = new Map();
const copy = (value) => JSON.parse(JSON.stringify(value));
const settle = async () => { for (let i = 0; i < 100; i++) await Promise.resolve(); };
const deferred = () => {
  let resolve, reject;
  const promise = new Promise((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
};
const monitor = (fingerprint, isPrimary = fingerprint === "P") => ({
  id: fingerprint, fingerprint, isPrimary, x: 0, y: 0,
  width: 1200, height: 800, scaleFactor: 1,
});
const item = (id, ext = "txt", kind = "file") => ({
  id, path: id, displayName: id.split("\\").pop(), ext, kind, isBroken: false,
});
const fence = (id, items = [], extra = {}) => ({
  id, title: id, anchor: { xPct: .1, yPct: .1 },
  size: { w: 320, h: 260 }, collapsed: false, items, ...extra,
});
const rule = { id: "txt", name: "txt", enabled: true, exts: ["txt"], matchFolders: false, targetFence: "Docs" };
const documentLayout = (primary = [fence("U")], secondary = []) => ({
  version: 1, monitors: { P: { fences: primary }, S: { fences: secondary } }, unassignedFenceId: "U",
});
const settings = { version: 1, language: "system", themeMode: "system", iconSize: "medium", style: "solid", opacity: .6, snapGrid: true, reducedMotion: false };

function harness({ layout = documentLayout(), items = [], fingerprint = "P", authority } = {}) {
  const database = authority ?? { layout: copy(layout) };
  const controls = { monitors: [monitor("P"), monitor("S")], desktopItems: copy(items) };
  const calls = { reads: 0, monitors: 0, saves: [], rejections: [], renames: [], launches: [] };
  const modules = new Map(), timers = new Map(), events = new Map(), windowEvents = new Map();
  let timerId = 0, uuid = 0, renderedRoot, currentRender;
  const create = (initialize) => {
    const api = createStore(initialize);
    return Object.assign((select = (state) => state) => select(api.getState()), api);
  };
  const window = {
    innerWidth: 1200, innerHeight: 800, devicePixelRatio: 1,
    setTimeout(fn, delay) { timers.set(++timerId, { fn, delay }); return timerId; },
    clearTimeout(id) { timers.delete(id); },
    addEventListener(type, fn) { if (!windowEvents.has(type)) windowEvents.set(type, new Set()); windowEvents.get(type).add(fn); },
    removeEventListener(type, fn) { windowEvents.get(type)?.delete(fn); },
    matchMedia: () => ({ matches: false }),
  };
  class HTMLElement {
    constructor(onFocus = () => {}) { this.onFocus = onFocus; this.isConnected = true; this.style = {}; this.children = []; }
    focus() { document.activeElement = this; this.onFocus(); }
    contains(node) { return node === this || this.children.includes(node); }
    querySelector() { return this.children[0]; }
    getBoundingClientRect() { return { width: 150, height: 240 }; }
  }
  const document = {
    getElementById: () => ({}), elementFromPoint: () => null, querySelector: () => null,
    documentElement: { dataset: {}, style: { setProperty() {} } },
  };
  document.body = new HTMLElement();
  document.activeElement = document.body;
  const react = {
    createElement: (type, props, ...children) => ({ type, props: { ...props, children } }),
    Fragment: "fragment", StrictMode: "strict", useCallback: (fn) => fn,
    useEffect(fn) { currentRender.effects.push(fn); },
    useRef(initial) {
      const index = currentRender.refIndex++;
      return currentRender.refs[index] ??= { current: initial };
    },
    useState(initial) {
      const context = currentRender, index = context.stateIndex++;
      if (!(index in context.states)) context.states[index] = initial;
      return [context.states[index], (next) => {
        context.states[index] = typeof next === "function" ? next(context.states[index]) : next;
      }];
    },
  };
  const subscribe = async (name, cb) => {
    if (!events.has(name)) events.set(name, new Set());
    events.get(name).add(cb);
    return () => events.get(name).delete(cb);
  };
  const ipc = {
    async loadLayout() {
      calls.reads++;
      if (controls.readError) throw controls.readError;
      if (controls.readHook) return controls.readHook();
      return copy(database.layout);
    },
    async listMonitors() {
      calls.monitors++;
      if (controls.monitorError) throw controls.monitorError;
      return copy(controls.monitors);
    },
    async saveMonitorLayout(fp, section, unassignedFenceId, retire = []) {
      const args = copy([fp, section, unassignedFenceId, retire]);
      calls.saves.push(args);
      try {
        if (controls.saveHook) await controls.saveHook(...args);
        // Model the strict backend contract: never permit a duplicate to make init pass.
        if (fp !== fingerprint) throw Error("layout fingerprint does not belong to this window");
        const live = new Map(controls.monitors.map((m) => [m.fingerprint, m]));
        if (!live.has(fp)) throw Error("layout owner monitor is not online");
        if (retire.some((old) => live.has(old))) throw Error("cannot retire an online monitor layout");
        const foreignItems = new Set(), foreignFences = new Set();
        for (const [other, partition] of Object.entries(database.layout.monitors)) {
          if (other === fp || !live.has(other)) continue;
          for (const f of partition.fences) {
            foreignFences.add(f.id);
            f.items.forEach((id) => foreignItems.add(id));
          }
        }
        const localItems = new Set(), localFences = new Set();
        for (const f of section.fences) {
          if (foreignFences.has(f.id) || localFences.has(f.id)) throw Error("fence already belongs to a monitor: " + f.id);
          localFences.add(f.id);
          for (const id of f.items) {
            if (foreignItems.has(id) || localItems.has(id)) throw Error("desktop item already has another fence: " + id);
            localItems.add(id);
          }
        }
        const next = copy(database.layout);
        for (const old of retire) delete next.monitors[old];
        next.monitors[fp] = copy(section);
        if (live.get(fp).isPrimary && unassignedFenceId != null) {
          if (!section.fences.some((f) => f.id === unassignedFenceId && f.portalPath == null)) {
            throw Error("default fence must belong to the primary monitor");
          }
          next.unassignedFenceId = unassignedFenceId;
        }
        if (next.unassignedFenceId != null && !Object.values(next.monitors).some((partition) =>
          partition.fences.some((f) => f.id === next.unassignedFenceId && f.portalPath == null),
        )) throw Error("default fence no longer exists; reload layout before saving");
        database.layout = next;
      } catch (error) {
        calls.rejections.push(String(error));
        throw error;
      }
    },
    listDesktopItems: async () => copy(controls.desktopItems),
    getIcon: async () => "bitmap",
    async renameItem(...args) {
      calls.renames.push(args);
      if (controls.renameHook) return controls.renameHook(...args);
      return path.win32.join(path.win32.dirname(args[0]), args[1]);
    },
    launchItem: async (id) => { calls.launches.push(id); },
    showContextMenu: async () => {}, deleteItems: async () => {},
    setInteractiveRegions: async () => {}, foreignWindowAt: async () => false,
    beginDragOut: async () => {}, importFiles: async () => [],
    getWindowMonitor: async () => {
      if (controls.windowMonitorError) throw controls.windowMonitorError;
      return monitor(fingerprint);
    },
    loadSettings: async () => settings,
    loadRules: async () => { if (controls.rulesError) throw controls.rulesError; return []; },
    onDesktopItemsChanged: (cb) => subscribe("desktop", cb),
    onRulesChanged: (cb) => subscribe("rules", cb),
    onSettingsChanged: (cb) => subscribe("settings", cb),
    onTrayCommand: (cb) => subscribe("tray", cb),
    onFenceCreateDrag: (cb) => subscribe("create", cb),
  };
  function load(relative) {
    const file = path.resolve(root, relative);
    if (modules.has(file)) return modules.get(file).exports;
    const module = { exports: {} }; modules.set(file, module);
    if (!compiled.has(file)) {
      compiled.set(file, ts.transpileModule(fs.readFileSync(file, "utf8"), {
        compilerOptions: { target: ts.ScriptTarget.ES2021, module: ts.ModuleKind.CommonJS, jsx: ts.JsxEmit.React, esModuleInterop: true },
        fileName: file,
      }).outputText);
    }
    const require = (name) => {
      if (name === "zustand") return { create };
      if (name === "@/ipc") return ipc;
      if (name === "@/i18n") return { t: (key, options = {}) => [key, ...Object.values(options)].join(" "), changeLanguage: async () => {} };
      if (name === "@/stores/settingsStore") return { DEFAULT_SETTINGS: settings };
      if (name === "react") return react;
      if (name === "react-dom/client") return { createRoot: () => ({ render: (tree) => { renderedRoot = tree; } }) };
      if (name === "react-i18next") return { useTranslation: () => ({ t: (key, options = {}) => [key, ...Object.values(options)].join(" "), i18n: { language: "zh-CN" } }) };
      if (name === "@tauri-apps/api/webview") return { getCurrentWebview: () => ({ onDragDropEvent: (cb) => subscribe("drop", cb) }) };
      if (name.endsWith(".css")) return {};
      const target = name.startsWith("@/") ? path.join(root, "src", name.slice(2)) : path.resolve(path.dirname(file), name);
      const extension = fs.existsSync(target + ".ts") ? ".ts" : ".tsx";
      assert(target.startsWith(path.join(root, "src") + path.sep), "Unexpected production module import");
      return load(target + extension);
    };
    vm.runInNewContext(compiled.get(file), {
      module, exports: module.exports, require, window, document, HTMLElement,
      setTimeout: window.setTimeout, clearTimeout: window.clearTimeout,
      requestAnimationFrame: () => {}, crypto: { randomUUID: () => fingerprint + "-uuid-" + ++uuid },
      console: { error() {}, warn() {}, log() {} },
    }, { filename: file });
    return module.exports;
  }
  const icons = load("src/stores/iconStore.ts").useIconStore;
  const store = load("src/stores/layoutStore.ts").useLayoutStore;
  const ui = load("src/stores/uiStore.ts").useUiStore;
  const setItems = (list) => {
    controls.desktopItems = copy(list);
    icons.setState({ items: Object.fromEntries(list.map((it) => [it.id, copy(it)])) });
  };
  setItems(items);
  const seed = (fences = database.layout.monitors[fingerprint]?.fences ?? [], unassignedFenceId = database.layout.unassignedFenceId) => {
    store.setState({ fingerprint, isPrimary: fingerprint === "P", ready: true, fences: copy(fences), unassignedFenceId });
  };
  const render = (type, props = {}, states = []) => {
    const context = { type, props, states, refs: [], effects: [], stateIndex: 0, refIndex: 0 };
    return rerender(context);
  };
  const rerender = (context) => {
    currentRender = context;
    context.stateIndex = 0; context.refIndex = 0; context.effects = [];
    context.tree = context.type(context.props);
    currentRender = undefined;
    return context;
  };
  const setup = (context) => context.effects.map((fn) => fn());
  const emit = async (type, payload) => {
    for (const fn of [...(events.get(type) ?? [])]) await fn(payload);
    await settle();
  };
  const flushSaves = async () => {
    for (const [id, timer] of [...timers]) if (timer.delay === 500) { timers.delete(id); timer.fn(); }
    await settle();
  };
  const runTimers = () => {
    for (const [id, timer] of [...timers]) { timers.delete(id); timer.fn(); }
  };
  const init = (m = monitor(fingerprint), rules = []) => store.getState().init(m, Object.values(icons.getState().items), rules);
  return { database, controls, calls, store, icons, ui, seed, setItems, init, load, render, rerender, setup, emit, flushSaves, runTimers, events, dom: { document, HTMLElement }, get root() { return renderedRoot; } };
}
function find(node, predicate) {
  if (Array.isArray(node)) { for (const child of node) { const found = find(child, predicate); if (found) return found; } }
  else if (node && typeof node === "object") { if (predicate(node)) return node; return find(node.props?.children, predicate); }
}
const ids = (h) => copy(h.store.getState().fences.flatMap((f) => f.items));
const state = (h) => copy({ fences: h.store.getState().fences, unassignedFenceId: h.store.getState().unassignedFenceId });
function assertUnassigned(h) {
  const current = h.store.getState();
  const target = current.fences.find((f) => f.id === current.unassignedFenceId);
  assert(target && !target.portalPath, "Default target must reference an existing ordinary fence");
  return target;
}
function renameInput(h, id, draft) {
  const target = h.store.getState().fences.find((f) => f.items.includes(id));
  h.ui.getState().setRenamingItem(id);
  const rendered = h.render(h.load("src/windows/fence/IconItem.tsx").IconItem,
    { id, fenceId: target.id, iconSize: 48, onIconMouseDown() {}, onLaunch() {} }, [draft]);
  return find(rendered.tree, (node) => node.type === "input").props;
}

for (const outsideClick of [false, true]) test(`Fence menu: ${outsideClick ? "outside click keeps the newly focused selection" : "Escape restores the previous focused item"}`, () => {
  const h = harness({ layout: documentLayout([fence("U", ["a", "b"])]), items: [item("a"), item("b")] });
  h.seed();
  const { document, HTMLElement } = h.dom;
  const itemElement = (id) => {
    const context = h.render(h.load("src/windows/fence/IconItem.tsx").IconItem, { id, fenceId: "U", iconSize: 48, onIconMouseDown() {}, onLaunch() {} });
    return new HTMLElement(context.tree.props.onFocus);
  };
  const a = itemElement("a"), b = itemElement("b");
  a.focus();
  h.ui.getState().setMenu({ fenceId: "U", x: 1190, y: 790 });
  const context = h.render(h.load("src/windows/fence/FenceCanvas.tsx").FenceCanvas, { iconSize: 48 });
  const menu = find(context.tree, (node) => node.props?.role === "menu");
  const element = new HTMLElement();
  element.children.push(new HTMLElement());
  menu.props.ref.current = element;
  const cleanup = h.setup(context);
  assert.equal(document.activeElement, element.children[0]);
  assert.equal(element.style.left, "1046px");
  assert.equal(element.style.top, "556px");
  if (outsideClick) { b.focus(); h.ui.getState().setMenu(null); }
  else menu.props.onKeyDown({ key: "Escape", preventDefault() {}, stopPropagation() {} });
  cleanup.forEach((fn) => { if (typeof fn === "function") fn(); });
  assert.equal(document.activeElement, outsideClick ? b : a);
  assert.deepEqual(copy(h.ui.getState().selection.ids), [outsideClick ? "b" : "a"]);
  assert.deepEqual(ids(h), ["a", "b"]);
  assert.equal(h.calls.saves.length, 0, "focus must never persist a layout");
  assert.equal(h.calls.launches.length, 0, "menu close must not launch an item");
});

test("Fence details: desktop seconds use the current language and preserve zero/unknown metadata", () => {
  const file = { ...item("report.pdf"), modified: 1797955200, size: 0 };
  const h = harness({ layout: documentLayout([fence("U", [file.id])]), items: [file] });
  h.seed();
  const context = h.render(h.load("src/windows/fence/IconItem.tsx").IconItem, { id: file.id, fenceId: "U", iconSize: 24, details: true, fenceWidth: 660, onIconMouseDown() {}, onLaunch() {} });
  const expected = new Intl.DateTimeFormat("zh-CN", { year: "numeric", month: "2-digit", day: "2-digit" }).format(new Date(file.modified * 1000));
  assert(find(context.tree, (node) => node.props?.children?.includes(expected)), "date uses seconds-to-milliseconds conversion and Chinese formatting");
  assert(find(context.tree, (node) => node.props?.children?.includes("0 B")));
  h.setItems([{ ...file, modified: null, size: null }]);
  h.rerender(context);
  assert(find(context.tree, (node) => node.props?.children?.includes("—")));
  assert.equal(h.calls.saves.length, 0);
});

// FB-01: fresh authoritative ownership, local-state rebase and ordered async work.
test("FB-01: desktop reconciliation leaves secondary ownership intact", async () => {
  const h = harness({ layout: documentLayout([fence("U", ["a"])], [fence("S1", ["b"])]), items: [item("a"), item("b"), item("c")] });
  h.seed(); await h.store.getState().handleItemsChanged([], []);
  assert.deepEqual(ids(h), ["a", "c"]);
  assert.deepEqual(h.database.layout.monitors.S.fences[0].items, ["b"]);
});
test("FB-01: foreign ownership is refreshed on every reconciliation, including releases", async () => {
  const h = harness({ layout: documentLayout([fence("U", ["a"])], [fence("S1", ["b"])]), items: [item("a"), item("b"), item("c")] });
  h.seed(); await h.store.getState().handleItemsChanged([], []);
  h.database.layout.monitors.S.fences[0].items = ["b", "c"];
  await h.store.getState().handleItemsChanged([], []);
  assert.deepEqual(ids(h), ["a"]);
  h.database.layout.monitors.S.fences[0].items = ["c"];
  await h.store.getState().handleItemsChanged([], []);
  assert.deepEqual(ids(h), ["a", "b"]);
  assert(h.calls.reads >= 3);
});
test("FB-01: arrange refreshes foreign ownership and preserves local virtual icons", async () => {
  const h = harness({ layout: documentLayout([fence("U", ["shell", "a"])], [fence("S1", ["b"])]), items: [item("shell", "", "virtual"), item("a"), item("b"), item("c")] });
  h.seed(); await h.store.getState().arrangeAll(Object.values(h.icons.getState().items), [rule]);
  assert.deepEqual(ids(h).sort(), ["a", "c", "shell"]);
  h.database.layout.monitors.S.fences[0].items.push("c");
  await h.store.getState().arrangeAll(Object.values(h.icons.getState().items), [rule]);
  assert.deepEqual(ids(h).sort(), ["a", "shell"]);
  assert(h.store.getState().fences.find((f) => f.id === "U").items.includes("shell"));
});
test("FB-01: delayed authority reads do not overwrite newer local edits", async () => {
  const h = harness({ items: [item("a")] }); h.seed();
  const read = deferred(); h.controls.readHook = () => read.promise;
  const pending = h.store.getState().handleItemsChanged([], []); await settle();
  const id = h.store.getState().createFence({ x: 20, y: 20, w: 200, h: 200 });
  h.store.getState().renameFence(id, "Keep this title");
  read.resolve(copy(h.database.layout)); await pending;
  assert.equal(h.store.getState().fences.find((f) => f.id === id).title, "Keep this title");
  assert.deepEqual(ids(h), ["a"]);
});
test("FB-01: overlapping reconciliation requests serialize authority reads", async () => {
  const h = harness({ items: [item("a")] }); h.seed();
  const first = deferred(); let reads = 0;
  h.controls.readHook = () => ++reads === 1 ? first.promise : Promise.resolve(copy(h.database.layout));
  const a = h.store.getState().handleItemsChanged([], []);
  const b = h.store.getState().handleItemsChanged([], [rule]); await settle();
  assert.equal(reads, 1);
  first.resolve(copy(h.database.layout)); await Promise.all([a, b]);
  assert.equal(reads, 2); assert.deepEqual(ids(h), ["a"]);
});
test("FB-01: failed authority reads neither change nor save layout, and queue recovers", async () => {
  const h = harness({ items: [item("new")] }); h.seed(); const before = state(h);
  h.controls.readError = Error("layout unavailable");
  await assert.rejects(async () => h.store.getState().handleItemsChanged([], []), /layout unavailable/);
  assert.deepEqual(state(h), before); assert.equal(h.calls.saves.length, 0);
  delete h.controls.readError; await h.store.getState().handleItemsChanged([], []);
  assert.deepEqual(ids(h), ["new"]);
});
test("FB-01: arrange does not resurrect items removed during an authority read", async () => {
  const h = harness({ layout: documentLayout([fence("U", ["a"])]), items: [item("a")] }); h.seed();
  const read = deferred(); h.controls.readHook = () => read.promise;
  const pending = h.store.getState().arrangeAll([item("a")], []); await settle();
  h.setItems([]); read.resolve(copy(h.database.layout)); await pending;
  assert.deepEqual(ids(h), []);
});

// LAY-01: default reference and membership remain valid after deletion/undo.
test("LAY-01: deleting an empty default creates a valid replacement", async () => {
  const h = harness(); h.seed(); h.store.getState().deleteFence("U"); assertUnassigned(h);
  h.setItems([item("unmatched", "zzz")]); await h.store.getState().handleItemsChanged([], []);
  assert.deepEqual(ids(h), ["unmatched"]);
});
test("LAY-01: deleting a populated default and undoing restores its reference", async () => {
  const h = harness({ layout: documentLayout([fence("U", ["a"]), fence("B", ["b"])]), items: [item("a"), item("b")] }); h.seed();
  const snapshot = state(h); h.store.getState().deleteFence("U"); assertUnassigned(h);
  h.store.getState().restoreFences(snapshot.fences, snapshot.unassignedFenceId);
  assert.equal(assertUnassigned(h).id, "U");
  h.setItems([item("a"), item("b"), item("new", "zzz")]);
  await h.store.getState().handleItemsChanged([], []);
  await h.store.getState().arrangeAll(Object.values(h.icons.getState().items), []);
  assertUnassigned(h); assert.deepEqual(ids(h).sort(), ["a", "b", "new"]);
});
test("LAY-01: a missing or portal default is repaired without removing portal metadata", async () => {
  const portal = fence("portal", [], { portalPath: "D:\\Docs", portalSort: "mtime" });
  const h = harness({ layout: documentLayout([portal]), items: [item("new", "zzz")] }); h.seed([portal], "portal");
  await h.store.getState().handleItemsChanged([], []); assertUnassigned(h);
  assert.deepEqual(copy(h.store.getState().fences.find((f) => f.id === "portal")), portal);
  assert.deepEqual(ids(h), ["new"]);
});
test("LAY-01: secondary deletion does not replace the global primary default ID", async () => {
  const h = harness({ fingerprint: "S", layout: documentLayout([fence("U", ["a"])], [fence("S1", ["b"])]), items: [item("a"), item("b")] }); h.seed();
  h.store.getState().deleteFence("S1"); await h.flushSaves();
  assert.equal(h.store.getState().unassignedFenceId, "U");
  assert.equal(h.database.layout.unassignedFenceId, "U"); assert.deepEqual(ids(h), ["b"]);
});
test("LAY-01: canvas Undo passes the default reference from the deleted snapshot", async () => {
  const h = harness({ layout: documentLayout([fence("U", ["a"])]), items: [item("a")] }); h.seed();
  h.ui.getState().setMenu({ fenceId: "U", x: 10, y: 10 });
  const rendered = h.render(h.load("src/windows/fence/FenceCanvas.tsx").FenceCanvas, { iconSize: 48 });
  find(rendered.tree, (node) => node.props?.children?.includes("fence.delete")).props.onClick();
  h.ui.getState().toast.onUndo(); assert.equal(assertUnassigned(h).id, "U"); assert.deepEqual(ids(h), ["a"]);
});

// FB-03: exercise actual IconItem callbacks, not a copied rename algorithm.
test("FB-03: failed rename to an existing destination never changes either membership", async () => {
  const a = "C:\\Desk\\a.txt", b = "C:\\Desk\\b.txt";
  const h = harness({ layout: documentLayout([fence("U", [a]), fence("B", [b])]), items: [item(a), item(b)] }); h.seed();
  const before = state(h), operation = deferred(); h.controls.renameHook = () => operation.promise;
  renameInput(h, a, "b.txt").onBlur(); await settle(); assert.deepEqual(state(h), before);
  operation.reject(Error("destination exists")); await settle(); await h.flushSaves();
  assert.deepEqual(state(h), before); assert.equal(h.calls.saves.length, 0);
  assert(h.ui.getState().toast.msg.includes("destination exists"));
});
test("FB-03: success commits after IPC and retains the source position", async () => {
  const a = "C:\\Desk\\a.txt", b = "C:\\Desk\\b.txt";
  const h = harness({ layout: documentLayout([fence("U", ["before", a, "after"])]), items: [item("before"), item(a), item("after")] }); h.seed();
  h.ui.getState().setSelection("U", [a]);
  const operation = deferred(); h.controls.renameHook = () => operation.promise;
  renameInput(h, a, "b.txt").onBlur(); await settle(); assert.deepEqual(ids(h), ["before", a, "after"]);
  operation.resolve(path.win32.join(path.win32.dirname(a), "b.txt")); await settle();
  assert.deepEqual(ids(h), ["before", b, "after"]);
  assert(h.icons.getState().items[b]); assert(!h.icons.getState().items[a]);
  assert.deepEqual(copy(h.ui.getState().selection.ids), [b]);
});
test("FB-03: watcher before rename completion does not lose the manual fence", async () => {
  const a = "C:\\Desk\\a.txt", b = "C:\\Desk\\b.txt";
  const h = harness({ layout: documentLayout([fence("U"), fence("Manual", [a])]), items: [item(a)] }); h.seed();
  const operation = deferred(); h.controls.renameHook = () => operation.promise;
  renameInput(h, a, "b.txt").onBlur(); await settle();
  h.icons.getState().applyChange({ added: [item(b)], removed: [a], renamed: [] });
  await h.store.getState().handleItemsChanged([a], [rule]);
  operation.resolve(path.win32.join(path.win32.dirname(a), "b.txt")); await settle();
  assert.deepEqual(copy(h.store.getState().fences.find((f) => f.id === "Manual").items), [b]);
  assert.deepEqual(ids(h), [b]);
});
test("FB-03: deleting the source fence during rename keeps the committed item in its receiver", async () => {
  const a = "C:\\Desk\\a.txt", b = "C:\\Desk\\b.txt";
  const h = harness({ layout: documentLayout([fence("U"), fence("Manual", [a])]), items: [item(a)] }); h.seed();
  const operation = deferred(); h.controls.renameHook = () => operation.promise;
  renameInput(h, a, "b.txt").onBlur(); await settle(); h.store.getState().deleteFence("Manual");
  operation.resolve(path.win32.join(path.win32.dirname(a), "b.txt")); await settle();
  assert.deepEqual(copy(assertUnassigned(h).items), [b]); assert.deepEqual(ids(h), [b]);
});
test("FB-03: Enter plus blur issues only one rename request", async () => {
  const a = "C:\\Desk\\a.txt"; const h = harness({ layout: documentLayout([fence("U", [a])]), items: [item(a)] }); h.seed();
  const operation = deferred(); h.controls.renameHook = () => operation.promise;
  const input = renameInput(h, a, "b.txt"); input.onKeyDown({ key: "Enter", stopPropagation() {} }); input.onBlur();
  await settle(); assert.equal(h.calls.renames.length, 1); operation.resolve(path.win32.join(path.win32.dirname(a), "b.txt")); await settle();
});

// FB-04: failed authority reads are not empty layouts or permission to retire partitions.
for (const [name, key] of [["layout", "readError"], ["monitors", "monitorError"]]) {
  test("FB-04: " + name + " read failure performs no save and remains retryable", async () => {
    const h = harness({ layout: documentLayout([fence("U", ["a"])], [fence("S1", ["b"])]), items: [item("a"), item("b")] });
    const before = copy(h.database.layout); h.controls[key] = Error(name + " unavailable");
    await assert.rejects(h.init(), /unavailable/);
    assert.equal(h.calls.saves.length, 0); assert.equal(h.store.getState().ready, false); assert.deepEqual(h.database.layout, before);
    delete h.controls[key]; await h.init(); assert.equal(h.store.getState().ready, true); assert.deepEqual(ids(h), ["a"]);
    assert.deepEqual(h.database.layout.monitors.S.fences[0].items, ["b"]);
  });
}
test("FB-04: absent monitor identity and empty monitor query cannot create a dev partition", async () => {
  const h = harness(); await assert.rejects(h.init(null)); assert.equal(h.calls.saves.length, 0);
  h.controls.monitors = []; await assert.rejects(h.init()); assert.equal(h.calls.saves.length, 0);
  h.controls.monitors = [monitor("P")]; await h.init(); assert.equal(h.store.getState().fingerprint, "P");
});
test("FB-04: concurrent initialization waits for the same successful read/commit", async () => {
  const h = harness(), read = deferred(); h.controls.readHook = () => read.promise;
  const a = h.init(); let secondFinished = false;
  const b = h.init().then(() => { secondFinished = true; }); await settle();
  assert.equal(secondFinished, false); assert.equal(h.calls.reads, 1);
  read.resolve(copy(h.database.layout)); await Promise.all([a, b]);
  assert.equal(h.calls.saves.length, 1); assert.equal(h.store.getState().ready, true);
});
test("FB-04: valid first install still creates and saves one populated default", async () => {
  const h = harness({ layout: { version: 1, monitors: {}, unassignedFenceId: null }, items: [item("a"), item("b")] });
  await h.init(); assertUnassigned(h); assert.deepEqual(ids(h), ["a", "b"]); assert.equal(h.calls.saves.length, 1);
});
test("FB-04: orphan retirement is one-shot; a reconnected partition is not retired again", async () => {
  const layout = documentLayout(); layout.monitors.O = { fences: [fence("Old", ["old"])] };
  const h = harness({ layout, items: [item("old")] }); await h.init();
  assert.deepEqual(h.calls.saves[0][3], ["O"]);
  h.database.layout.monitors.O = { fences: [fence("Reconnected", ["foreign"])] };
  h.setItems([item("old"), item("foreign"), item("new")]);
  await h.store.getState().handleItemsChanged([], []); await h.flushSaves();
  assert(h.database.layout.monitors.O); assert(!ids(h).includes("foreign"));
  assert(h.calls.saves.slice(1).every((args) => args[3].length === 0));
});
for (const key of ["windowMonitorError", "rulesError"]) {
  test("FB-04: bootstrap rejects " + key + " without structural persistence", async () => {
    const h = harness(); h.controls[key] = Error("authority unavailable"); h.load("src/windows/fence/main.tsx");
    h.setup(h.render(h.root.props.children[0].type)); await settle();
    assert.equal(h.calls.saves.length, 0); assert.equal(h.store.getState().ready, false);
  });
}


// Bounded interleavings at the authority-read and rename-commit boundaries.
test("FB-01: a rejected ownership commit is recomputed from a fresh snapshot", async () => {
  const h = harness({ items: [item("new")] }); h.seed(); let commits = 0;
  h.controls.saveHook = async () => {
    if (++commits === 1) {
      h.database.layout.monitors.S.fences = [fence("S1", ["new"])];
      throw Error("ownership conflict");
    }
  };
  await h.store.getState().handleItemsChanged([], []);
  assert.deepEqual(ids(h), []); assert.equal(h.calls.reads, 2); assert.equal(commits, 2);
  assert.deepEqual(h.database.layout.monitors.S.fences[0].items, ["new"]);
});
test("LAY-01: a secondary save rereads a default ID changed by the primary", async () => {
  const h = harness({ fingerprint: "S", layout: documentLayout([fence("U")], [fence("S1", ["b"])]), items: [item("b")] }); h.seed();
  h.store.getState().deleteFence("S1");
  h.database.layout.monitors.P.fences = [fence("Replacement")]; h.database.layout.unassignedFenceId = "Replacement";
  await h.flushSaves(); assert.equal(h.database.layout.unassignedFenceId, "Replacement");
  assert.equal(h.calls.saves.at(-1)[2], "Replacement");
});
test("FB-01: a slow structural save cannot overwrite a later local save", async () => {
  const h = harness({ items: [item("a")] }); h.seed(); const firstWrite = deferred(); let writes = 0;
  h.controls.saveHook = () => ++writes === 1 ? firstWrite.promise : Promise.resolve();
  const update = h.store.getState().handleItemsChanged([], []); await settle();
  const created = h.store.getState().createFence({ x: 10, y: 10, w: 200, h: 200 });
  await h.flushSaves(); assert.equal(writes, 1);
  firstWrite.resolve(); await update; await settle();
  assert.equal(writes, 2); assert(h.database.layout.monitors.P.fences.some((f) => f.id === created));
});
test("FB-04: bootstrap Retry reloads authority and registers one set of handlers", async () => {
  const h = harness(); h.controls.readError = Error("read failed"); h.load("src/windows/fence/main.tsx");
  const view = h.render(h.root.props.children[0].type), cleanups = h.setup(view); await settle();
  h.rerender(view);
  const button = find(view.tree, (node) => node.type === "button"); assert(button);
  button.props.onClick(); for (const cleanup of cleanups) cleanup?.();
  delete h.controls.readError; h.setup(h.rerender(view)); await settle();
  assert.equal(h.store.getState().ready, true); assert.equal(h.calls.saves.length, 1);
  for (const name of ["desktop", "rules", "settings", "tray"]) assert.equal(h.events.get(name).size, 1);
});
test("FB-03: arrange during a failed colliding rename cannot drop the existing destination", async () => {
  const a = "C:\\Desk\\a.txt", b = "C:\\Desk\\b.txt";
  const h = harness({ layout: documentLayout([fence("U", [a]), fence("B", [b])]), items: [item(a), item(b)] }); h.seed();
  const operation = deferred(); h.controls.renameHook = () => operation.promise;
  renameInput(h, a, "b.txt").onBlur(); await settle();
  await h.store.getState().arrangeAll(Object.values(h.icons.getState().items), []);
  operation.reject(Error("destination exists")); await settle();
  assert.deepEqual(ids(h).sort(), [a, b]);
});
test("FB-03: a failed rename releases a watcher removal deferred while the request was pending", async () => {
  const a = "C:\\Desk\\a.txt", b = "C:\\Desk\\b.txt";
  const h = harness({ layout: documentLayout([fence("U", [a]), fence("B", [b])]), items: [item(a), item(b)] }); h.seed();
  const operation = deferred(); h.controls.renameHook = () => operation.promise;
  renameInput(h, a, "b.txt").onBlur(); await settle();
  h.icons.getState().applyChange({ added: [], removed: [a], renamed: [] });
  await h.store.getState().handleItemsChanged([a], []);
  operation.reject(Error("source was deleted externally")); await settle();
  assert.deepEqual(ids(h), [b]);
});
test("FB-03: successful rename retains hidden-extension semantics", async () => {
  const a = "C:\\Desk\\a.txt", b = "C:\\Desk\\Renamed.txt";
  const h = harness({ layout: documentLayout([fence("U", [a])]), items: [{ ...item(a), displayName: "a" }] }); h.seed();
  renameInput(h, a, "Renamed").onBlur(); await settle();
  assert.deepEqual(h.calls.renames, [[a, "Renamed.txt"]]);
  assert.deepEqual(ids(h), [b]); assert.equal(h.icons.getState().items[b].displayName, "Renamed");
});
test("FB-04: malformed authority data is not accepted as an empty first install", async () => {
  const h = harness(); h.controls.readHook = async () => null;
  await assert.rejects(h.init(), /Invalid layout snapshot/); assert.equal(h.calls.saves.length, 0);
  delete h.controls.readHook; await h.init(); assert.equal(h.store.getState().ready, true);
});
test("FB-04: initial commit failure does not publish ready and retries from authority", async () => {
  const h = harness(); h.controls.saveHook = async () => { throw Error("save failed"); };
  await assert.rejects(h.init(), /save failed/); assert.equal(h.store.getState().ready, false);
  h.database.layout.monitors.P.fences[0].title = "Updated while unavailable";
  delete h.controls.saveHook; await h.init();
  assert.equal(h.store.getState().fences[0].title, "Updated while unavailable");
});

test("FB-03: a destination created during a failed rename is reconciled when its reservation ends", async () => {
  const a = path.win32.join("C:/Desk", "a.txt"), b = path.win32.join("C:/Desk", "b.txt");
  const h = harness({ layout: documentLayout([fence("U", [a])]), items: [item(a)] }); h.seed();
  const operation = deferred(); h.controls.renameHook = () => operation.promise;
  renameInput(h, a, "b.txt").onBlur(); await settle();
  h.icons.getState().applyChange({ added: [item(b)], removed: [], renamed: [] });
  await h.store.getState().handleItemsChanged([], [rule]);
  operation.reject(Error("destination created concurrently")); await settle();
  assert.deepEqual(ids(h).sort(), [a, b]);
  assert(h.store.getState().fences.find((f) => f.title === "Docs").items.includes(b));
});
test("FB-01: two production stores respect a newly saved secondary assignment during events and arrange", async () => {
  const authority = { layout: documentLayout([fence("U", ["a"])], [fence("S1", ["b"])]) };
  const primary = harness({ authority, items: [item("a"), item("b")] });
  const secondary = harness({ authority, fingerprint: "S", items: [item("a"), item("b")] });
  await primary.init(); await secondary.init();
  primary.setItems([item("a"), item("b"), item("imported")]);
  secondary.setItems([item("a"), item("b"), item("imported")]);
  secondary.store.getState().assignItems(["imported"], "S1"); await secondary.flushSaves();
  await primary.store.getState().handleItemsChanged([], []);
  await primary.store.getState().arrangeAll(Object.values(primary.icons.getState().items), [rule]);
  assert.deepEqual(ids(primary), ["a"]); assert.deepEqual(ids(secondary), ["b", "imported"]);
  const all = Object.values(authority.layout.monitors).flatMap((section) => section.fences.flatMap((f) => f.items));
  assert.equal(new Set(all).size, all.length);
});


// New rename completion contract and legacy-layout startup integration regressions.
async function finishInitializations(clients, operations) {
  let done = false, failure;
  const finished = Promise.all(operations).then(() => { done = true; }, (error) => { failure = error; done = true; });
  for (let round = 0; round < 20 && !done; round++) {
    await settle();
    if (!done) clients.forEach((client) => client.runTimers());
  }
  await settle();
  assert(done, "Initialization must complete or fail within a bounded number of retry timers");
  await finished;
  if (failure) throw failure;
}
function holdFirstLayoutRead(client) {
  const gate = deferred();
  client.controls.readHook = () => client.calls.reads === 1 ? gate.promise : Promise.resolve(copy(client.database.layout));
  return gate;
}
for (const hiddenExtension of [false, true]) {
  test("FB-03: a different completed target preserves the predicted sibling; hidden extension=" + hiddenExtension, async () => {
    const a = path.win32.join("C:/Desk", "a.txt"), b = path.win32.join("C:/Desk", "b.txt");
    const actual = path.win32.join("C:/Desk", "b (2).txt");
    const source = { ...item(a), displayName: hiddenExtension ? "a" : "a.txt" };
    const h = harness({ layout: documentLayout([fence("U", [a]), fence("Sibling", [b])]), items: [source, item(b)] }); h.seed();
    const sibling = copy(h.store.getState().fences[1]), siblingItem = copy(h.icons.getState().items[b]);
    h.ui.getState().setSelection("U", [a]); h.controls.renameHook = async () => actual;
    renameInput(h, a, hiddenExtension ? "b" : "b.txt").onBlur(); await settle(); await h.flushSaves();
    assert.deepEqual(copy(h.store.getState().fences[0].items), [actual]);
    assert.deepEqual(copy(h.store.getState().fences[1]), sibling);
    assert.deepEqual(copy(h.icons.getState().items[b]), siblingItem);
    assert.equal(h.icons.getState().items[actual].displayName, hiddenExtension ? "b (2)" : "b (2).txt");
    assert.deepEqual(copy(h.ui.getState().selection.ids), [actual]);
    assert(!h.icons.getState().items[a]); assert.equal(h.calls.rejections.length, 0);
  });
}
test("FB-03: actual-path watcher data arriving first keeps source grouping and its sibling", async () => {
  const a = path.win32.join("C:/Desk", "a.txt"), b = path.win32.join("C:/Desk", "b.txt");
  const actual = path.win32.join("C:/Desk", "b (2).txt");
  const h = harness({ layout: documentLayout([fence("U"), fence("Manual", [a]), fence("Sibling", [b])]), items: [item(a), item(b)] }); h.seed();
  const operation = deferred(); h.controls.renameHook = () => operation.promise;
  renameInput(h, a, "b.txt").onBlur(); await settle();
  const actualItem = { ...item(actual), displayName: "Shell display name" };
  h.icons.getState().applyChange({ added: [actualItem], removed: [a], renamed: [] });
  await h.store.getState().handleItemsChanged([a], [rule]);
  operation.resolve(actual); await settle();
  assert.deepEqual(copy(h.store.getState().fences.find((f) => f.id === "Manual").items), [actual]);
  assert.deepEqual(copy(h.store.getState().fences.find((f) => f.id === "Sibling").items), [b]);
  assert.deepEqual(copy(h.icons.getState().items[actual]), actualItem);
  assert.deepEqual(ids(h).sort(), [actual, b].sort());
});
for (const reason of ["rename cancelled", "rename skipped: missing completion receipt", "rename permission error"]) {
  test("FB-03: two existing files remain unchanged after " + reason, async () => {
    const a = path.win32.join("C:/Desk", "a.txt"), b = path.win32.join("C:/Desk", "b.txt");
    const h = harness({ layout: documentLayout([fence("U", [a]), fence("Sibling", [b])]), items: [item(a), item(b)] }); h.seed();
    h.ui.getState().setSelection("U", [a]);
    const before = state(h), beforeItems = copy(h.icons.getState().items), selection = copy(h.ui.getState().selection);
    h.controls.renameHook = async () => { throw Error(reason); };
    renameInput(h, a, "b.txt").onBlur(); await settle(); await h.flushSaves();
    assert.deepEqual(state(h), before); assert.deepEqual(copy(h.icons.getState().items), beforeItems);
    assert.deepEqual(copy(h.ui.getState().selection), selection); assert.equal(h.calls.saves.length, 0);
    assert(h.ui.getState().toast.msg.includes(reason));
  });
}
for (const invalid of [undefined, null, ""]) {
  test("FB-03: an invalid completed-path result never falls back to the prediction: " + String(invalid), async () => {
    const a = path.win32.join("C:/Desk", "a.txt"), b = path.win32.join("C:/Desk", "b.txt");
    const h = harness({ layout: documentLayout([fence("U", [a]), fence("Sibling", [b])]), items: [item(a), item(b)] }); h.seed();
    const before = state(h); h.controls.renameHook = async () => invalid;
    renameInput(h, a, "b.txt").onBlur(); await settle(); await h.flushSaves();
    assert.deepEqual(state(h), before); assert(h.icons.getState().items[a]); assert(h.icons.getState().items[b]);
    assert.equal(h.calls.saves.length, 0); assert(h.ui.getState().toast);
  });
}
for (const first of ["P", "S"]) {
  test("FB-01: legacy duplicates converge with strict guard; first initialization=" + first, async () => {
    const secondaryFence = fence("Secondary", ["b"], { title: "Keep manual group", collapsed: true, viewMode: "tiles" });
    const layout = documentLayout([fence("U", ["a", "b"])], [secondaryFence]);
    if (first === "S") layout.monitors = { S: layout.monitors.S, P: layout.monitors.P };
    const authority = { layout: copy(layout) };
    const primary = harness({ authority, items: [item("a"), item("b")] });
    const secondary = harness({ authority, fingerprint: "S", items: [item("a"), item("b")] });
    const pRead = holdFirstLayoutRead(primary), sRead = holdFirstLayoutRead(secondary);
    const p = primary.init(), s = secondary.init(); p.catch(() => {}); s.catch(() => {});
    await settle();
    (first === "P" ? pRead : sRead).resolve(copy(layout)); await settle();
    if (first === "S") {
      assert.equal(secondary.store.getState().ready, false);
      assert(secondary.calls.rejections.some((error) => error.includes("desktop item already has another fence")));
      assert.deepEqual(secondary.calls.saves[0][1].fences[0], secondaryFence);
    }
    (first === "P" ? sRead : pRead).resolve(copy(layout));
    await finishInitializations([primary, secondary], [p, s]);
    assert(primary.store.getState().ready && secondary.store.getState().ready);
    assert.deepEqual(ids(primary), ["a"]); assert.deepEqual(ids(secondary), ["b"]);
    assert.deepEqual(copy(secondary.store.getState().fences[0]), secondaryFence);
    const all = Object.values(authority.layout.monitors).flatMap((section) => section.fences.flatMap((f) => f.items));
    assert.deepEqual(all.sort(), ["a", "b"]);
    if (first === "S") assert(secondary.calls.reads > 1);
  });
}
test("FB-01: init retries are bounded and never discard the secondary winner to satisfy the guard", async () => {
  const authority = { layout: documentLayout([fence("U", ["a", "b"])], [fence("Secondary", ["b"])]) };
  const before = copy(authority.layout);
  const secondary = harness({ authority, fingerprint: "S", items: [item("a"), item("b")] });
  await assert.rejects(finishInitializations([secondary], [secondary.init()]), /desktop item already has another fence/);
  assert.equal(secondary.calls.saves.length, 6);
  assert(secondary.calls.saves.every((args) => args[1].fences[0].items.includes("b")));
  assert.equal(secondary.store.getState().ready, false); assert.deepEqual(authority.layout, before);
  const primary = harness({ authority, items: [item("a"), item("b")] });
  await primary.init(); await secondary.init();
  assert(secondary.store.getState().ready); assert.deepEqual(ids(secondary), ["b"]);
});
test("LAY-01: late secondary old-default payload is ignored and the client adopts current authority", async () => {
  const layout = documentLayout([fence("PrimaryGroup", ["a"])], [fence("OldDefault", ["b"])]);
  layout.unassignedFenceId = "OldDefault";
  const authority = { layout: copy(layout) };
  const primary = harness({ authority, items: [item("a"), item("b")] });
  const secondary = harness({ authority, fingerprint: "S", items: [item("a"), item("b")] });
  const staleRead = holdFirstLayoutRead(secondary), s = secondary.init(); s.catch(() => {}); await settle();
  await primary.init(); const currentDefault = authority.layout.unassignedFenceId;
  assert.notEqual(currentDefault, "OldDefault");
  staleRead.resolve(copy(layout)); await s;
  assert.equal(secondary.calls.saves[0][2], "OldDefault");
  assert.equal(authority.layout.unassignedFenceId, currentDefault);
  assert.equal(secondary.store.getState().unassignedFenceId, currentDefault);
  secondary.store.getState().deleteFence("OldDefault"); await secondary.flushSaves();
  assert.equal(secondary.calls.rejections.length, 0);
  assert.equal(authority.layout.unassignedFenceId, currentDefault);
  assert.deepEqual(ids(secondary), ["b"]);
  assert(!authority.layout.monitors.S.fences.some((f) => f.id === "OldDefault"));
});
test("FB-04: an init retirement conflict rereads topology instead of replaying the old retire list", async () => {
  const h = harness({ layout: documentLayout([fence("U", ["a"])], [fence("Secondary", ["b"])]), items: [item("a"), item("b")] });
  h.controls.monitors = [monitor("P")]; let attempts = 0;
  h.controls.saveHook = async () => { if (++attempts === 1) h.controls.monitors = [monitor("P"), monitor("S")]; };
  await finishInitializations([h], [h.init()]);
  assert.equal(h.calls.saves.length, 2); assert.deepEqual(h.calls.saves[0][3], ["S"]); assert.deepEqual(h.calls.saves[1][3], []);
  assert.deepEqual(ids(h), ["a"]); assert.deepEqual(h.database.layout.monitors.S.fences[0].items, ["b"]);
  assert(h.calls.monitors >= 2);
});
