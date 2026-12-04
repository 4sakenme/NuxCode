#!/usr/bin/env node
// NuxCode Extension Host (Node.js / Bun) — Runs real VS Code .vsix extensions (including google.google-antigravity)
const fs = require("fs");
const path = require("path");
const http = require("http");
const os = require("os");
const readline = require("readline");
const Module = require("module");

class EventEmitter {
  constructor() {
    this._listeners = [];
    this.event = (listener, thisArgs) => {
      const fn = thisArgs ? listener.bind(thisArgs) : listener;
      this._listeners.push(fn);
      return { dispose: () => { this._listeners = this._listeners.filter((l) => l !== fn); } };
    };
  }
  fire(data) {
    for (const l of this._listeners) {
      try { l(data); } catch (err) { log("error", String(err)); }
    }
  }
  dispose() { this._listeners = []; }
}

class Disposable {
  constructor(fn) { this._fn = fn; }
  dispose() { if (this._fn) this._fn(); }
  static from(...items) {
    return new Disposable(() => items.forEach((i) => i && i.dispose && i.dispose()));
  }
}

function makeUri(p) {
  const fsPath = p || "";
  return {
    scheme: "file",
    authority: "",
    path: fsPath,
    fsPath,
    query: "",
    fragment: "",
    with: (c) => makeUri(c.path || fsPath),
    toString: () => `file://${fsPath}`,
    toJSON: () => ({ scheme: "file", path: fsPath, fsPath }),
  };
}

function makeNonFileUri(scheme, authority, p, query, fragment) {
  const uriPath = p || "";
  const q = query || "";
  const f = fragment || "";
  const formatStr = () => {
    let s = `${scheme}://${authority || ""}${uriPath}`;
    if (q) s += `?${q}`;
    if (f) s += `#${f}`;
    return s;
  };
  return {
    scheme,
    authority: authority || "",
    path: uriPath,
    fsPath: uriPath,
    query: q,
    fragment: f,
    with: (c) => makeNonFileUri(
      c.scheme !== undefined ? c.scheme : scheme,
      c.authority !== undefined ? c.authority : authority,
      c.path !== undefined ? c.path : uriPath,
      c.query !== undefined ? c.query : q,
      c.fragment !== undefined ? c.fragment : f
    ),
    toString: formatStr,
    toJSON: () => ({ scheme, authority: authority || "", path: uriPath, query: q, fragment: f }),
  };
}

function parseUri(raw) {
  const s = String(raw || "");
  if (/^[a-zA-Z][a-zA-Z0-9+.-]*:\/\//.test(s) && !s.startsWith("file://")) {
    try {
      const u = new URL(s);
      return makeNonFileUri(
        u.protocol.replace(/:$/, ""),
        u.host,
        u.pathname || "",
        u.search.replace(/^\?/, ""),
        u.hash.replace(/^#/, "")
      );
    } catch {}
  }
  if (s.startsWith("file://")) {
    return makeUri(s.slice("file://".length));
  }
  return makeUri(s);
}

let activeWorkspace = process.env.NUXCODE_WORKSPACE || process.cwd();
const commands = new Map();
const webviewProviders = new Map();
let latestWebviewHtml = "<html><body style='background:#0F172A;color:#E2E8F0;font-family:sans-serif;padding:24px'><h3>Antigravity Extension Host Ready</h3><p>Waiting for extension webview...</p></body></html>";
let webviewHtmlVersion = 1;
let webviewReceiveEmitter = new EventEmitter();
const pendingOutboundMessages = [];
let webviewPort = 0;

function sendJson(obj) {
  process.stdout.write(JSON.stringify(obj) + "\n");
}
function log(level, message) {
  sendJson({ jsonrpc: "2.0", method: "exthost/log", params: { level, message } });
}

// Start local 127.0.0.1 Webview Bridge HTTP server for embedded/external Webview rendering
const server = http.createServer((req, res) => {
  res.setHeader("Access-Control-Allow-Origin", "*");
  if (req.url === "/api/postMessage" && req.method === "POST") {
    let body = "";
    req.on("data", (c) => (body += c));
    req.on("end", () => {
      try {
        const msg = JSON.parse(body);
        webviewReceiveEmitter.fire(msg);
      } catch {}
      res.writeHead(200, { "Content-Type": "application/json" });
      res.end('{"ok":true}');
    });
    return;
  }
  if (req.url === "/api/poll") {
    const batch = pendingOutboundMessages.splice(0, pendingOutboundMessages.length);
    res.writeHead(200, { "Content-Type": "application/json" });
    res.end(JSON.stringify({ htmlVersion: webviewHtmlVersion, messages: batch }));
    return;
  }
  if (req.url === "/nuxcode-vscode-shim.js") {
    const shimJs = `
window.__nuxcodeHtmlVer = ${webviewHtmlVersion};
window.acquireVsCodeApi = () => ({
  postMessage: (msg) => {
    fetch('/api/postMessage', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(msg)
    }).catch(() => {});
  },
  getState: () => {
    try { return JSON.parse(localStorage.getItem('nuxcode_wv_state') || 'null'); }
    catch { return null; }
  },
  setState: (s) => {
    try { localStorage.setItem('nuxcode_wv_state', JSON.stringify(s)); } catch {}
  }
});
setInterval(async () => {
  try {
    const r = await fetch('/api/poll');
    const data = await r.json();
    if (data && typeof data.htmlVersion === 'number' && data.htmlVersion > window.__nuxcodeHtmlVer) {
      window.location.reload();
      return;
    }
    const msgs = Array.isArray(data) ? data : (data && Array.isArray(data.messages) ? data.messages : []);
    for (const m of msgs) {
      window.dispatchEvent(new MessageEvent('message', { data: m }));
    }
  } catch {}
}, 200);
`;
    res.writeHead(200, { "Content-Type": "application/javascript; charset=utf-8" });
    res.end(shimJs);
    return;
  }
  if (req.url && req.url.startsWith("/extfile/")) {
    const filePath = decodeURIComponent(req.url.slice("/extfile/".length));
    if (fs.existsSync(filePath) && fs.statSync(filePath).isFile()) {
      const ext = path.extname(filePath).toLowerCase();
      const ct = ext === ".js" ? "application/javascript" : ext === ".css" ? "text/css" : ext === ".svg" ? "image/svg+xml" : ext === ".png" ? "image/png" : "application/octet-stream";
      res.writeHead(200, { "Content-Type": ct });
      fs.createReadStream(filePath).pipe(res);
      return;
    }
  }
  // Inject external acquireVsCodeApi() bridge and strip restrictive CSP meta tags on loopback
  const shimTag = `<script src="http://127.0.0.1:${webviewPort}/nuxcode-vscode-shim.js"></script>`;
  const strippedHtml = latestWebviewHtml.replace(/<meta[^>]*http-equiv=["']?Content-Security-Policy["']?[^>]*>/gi, "");
  const html = strippedHtml.includes("<head>")
    ? strippedHtml.replace("<head>", "<head>" + shimTag)
    : shimTag + strippedHtml;
  res.writeHead(200, { "Content-Type": "text/html; charset=utf-8" });
  res.end(html);
});

server.listen(0, "127.0.0.1", () => {
  webviewPort = server.address().port;
  sendJson({
    jsonrpc: "2.0",
    method: "exthost/ready",
    params: {
      runtime: typeof globalThis.Bun !== "undefined" ? "bun" : `node ${process.version}`,
      webviewUrl: `http://127.0.0.1:${webviewPort}/`,
    },
  });
});

// Comprehensive VS Code API Shim
const noopEmitter = new EventEmitter();
const vscodeShim = {
  version: "1.96.0",
  EventEmitter,
  Disposable,
  CancellationTokenSource: class { constructor() { this.token = { isCancellationRequested: false, onCancellationRequested: noopEmitter.event }; } cancel() {} dispose() {} },
  ConfigurationTarget: { Global: 1, Workspace: 2, WorkspaceFolder: 3 },
  StatusBarAlignment: { Left: 1, Right: 2 },
  ViewColumn: { Active: -1, Beside: -2, One: 1, Two: 2, Three: 3 },
  UIKind: { Desktop: 1, Web: 2 },
  ProgressLocation: { SourceControl: 1, Window: 10, Notification: 15 },
  OverviewRulerLane: { Left: 1, Center: 2, Right: 4, Full: 7 },
  DecorationRangeBehavior: { OpenOpen: 0, ClosedClosed: 1, OpenClosed: 2, ClosedOpen: 3 },
  EndOfLine: { LF: 1, CRLF: 2 },
  TreeItemCollapsibleState: { None: 0, Collapsed: 1, Expanded: 2 },
  ExtensionMode: { Production: 1, Development: 2, Test: 3 },
  FileType: { Unknown: 0, File: 1, Directory: 2, SymbolicLink: 64 },
  DiagnosticSeverity: { Error: 0, Warning: 1, Information: 2, Hint: 3 },
  MarkdownString: class { constructor(v) { this.value = v || ""; } appendText(t) { this.value += t; return this; } appendMarkdown(t) { this.value += t; return this; } },
  ThemeColor: class { constructor(id) { this.id = id; } },
  ThemeIcon: class { constructor(id) { this.id = id; } },
  TreeItem: class { constructor(label) { this.label = label; } },
  Position: class { constructor(line, ch) { this.line = line; this.character = ch; } },
  Range: class { constructor(s, e) { this.start = s; this.end = e; } },
  Uri: {
    file: makeUri,
    parse: (s) => parseUri(s),
    joinPath: (base, ...segs) => {
      const joined = path.posix.join(base.path || base.fsPath || "", ...segs);
      if (base && base.scheme && base.scheme !== "file") {
        return makeNonFileUri(base.scheme, base.authority || "", joined, base.query || "", base.fragment || "");
      }
      return makeUri(path.join(base.fsPath || base.path || "", ...segs));
    },
  },
  env: {
    appName: "NuxCode",
    appRoot: process.cwd(),
    language: "en",
    machineId: "nuxcode-linux-host",
    sessionId: "nuxcode-session-1",
    uriScheme: "nuxcode",
    uiKind: 1,
    clipboard: {
      readText: async () => "",
      writeText: async (text) => sendJson({ jsonrpc: "2.0", method: "exthost/clipboard", params: { text } }),
    },
    openExternal: async (u) => {
      sendJson({ jsonrpc: "2.0", method: "exthost/openExternal", params: { url: String(u) } });
      return true;
    },
    asExternalUri: async (u) => u,
  },
  extensions: {
    all: [],
    getExtension: () => undefined,
    onDidChange: noopEmitter.event,
  },
  authentication: {
    getSession: async () => undefined,
    onDidChangeSessions: noopEmitter.event,
  },
  workspace: new Proxy({
    get workspaceFolders() {
      return [{ uri: makeUri(activeWorkspace), name: path.basename(activeWorkspace), index: 0 }];
    },
    textDocuments: [],
    fs: {
      readFile: async (u) => fs.promises.readFile(u.fsPath || u.path),
      writeFile: async (u, buf) => fs.promises.writeFile(u.fsPath || u.path, buf),
      stat: async (u) => { const st = await fs.promises.stat(u.fsPath || u.path); return { type: st.isDirectory() ? 2 : 1, ctime: st.ctimeMs, mtime: st.mtimeMs, size: st.size }; },
      readDirectory: async (u) => (await fs.promises.readdir(u.fsPath || u.path, { withFileTypes: true })).map((d) => [d.name, d.isDirectory() ? 2 : 1]),
      createDirectory: async (u) => fs.promises.mkdir(u.fsPath || u.path, { recursive: true }),
    },
    getConfiguration: () => ({
      get: (_k, def) => def,
      has: () => false,
      inspect: () => undefined,
      update: async () => {},
    }),
    createFileSystemWatcher: () => ({ onDidChange: noopEmitter.event, onDidCreate: noopEmitter.event, onDidDelete: noopEmitter.event, dispose: () => {} }),
    registerTextDocumentContentProvider: () => new Disposable(),
    onDidChangeConfiguration: noopEmitter.event,
    onDidChangeWorkspaceFolders: noopEmitter.event,
    onDidOpenTextDocument: noopEmitter.event,
    onDidCloseTextDocument: noopEmitter.event,
    onDidChangeTextDocument: noopEmitter.event,
    onDidSaveTextDocument: noopEmitter.event,
  }, {
    get(target, prop) {
      if (prop in target) return target[prop];
      if (typeof prop === "string" && prop.startsWith("register")) return () => new Disposable();
      if (typeof prop === "string" && prop.startsWith("onDid")) return noopEmitter.event;
      return undefined;
    },
  }),
  window: new Proxy({
    activeTextEditor: undefined,
    visibleTextEditors: [],
    state: { focused: true },
    onDidChangeActiveTextEditor: noopEmitter.event,
    onDidChangeVisibleTextEditors: noopEmitter.event,
    onDidChangeTextEditorSelection: noopEmitter.event,
    onDidChangeWindowState: noopEmitter.event,
    showInformationMessage: async (msg) => { sendJson({ jsonrpc: "2.0", method: "exthost/toast", params: { level: "info", message: String(msg) } }); },
    showWarningMessage: async (msg) => { sendJson({ jsonrpc: "2.0", method: "exthost/toast", params: { level: "warn", message: String(msg) } }); },
    showErrorMessage: async (msg) => { sendJson({ jsonrpc: "2.0", method: "exthost/toast", params: { level: "error", message: String(msg) } }); },
    createOutputChannel: (name) => ({
      name,
      append: (v) => {
        const s = String(v || "");
        const m = s.match(/https?:\/\/(?:localhost|127\.0\.0\.1):\d+\/#t=[A-Za-z0-9_-]+/);
        if (m) sendJson({ jsonrpc: "2.0", method: "exthost/hubReady", params: { url: m[0] } });
        log("info", `[${name}] ${s}`);
      },
      appendLine: (v) => {
        const s = String(v || "");
        const m = s.match(/https?:\/\/(?:localhost|127\.0\.0\.1):\d+\/#t=[A-Za-z0-9_-]+/);
        if (m) sendJson({ jsonrpc: "2.0", method: "exthost/hubReady", params: { url: m[0] } });
        log("info", `[${name}] ${s}`);
      },
      clear: () => {},
      show: () => {},
      hide: () => {},
      dispose: () => {},
    }),
    createStatusBarItem: () => ({ text: "", tooltip: "", command: "", show: () => {}, hide: () => {}, dispose: () => {} }),
    registerUriHandler: () => new Disposable(),
    registerTreeDataProvider: () => new Disposable(),
    registerTerminalLinkProvider: () => new Disposable(),
    registerWebviewPanelSerializer: () => new Disposable(),
    withProgress: async (_opts, task) => task({ report: () => {} }, { isCancellationRequested: false, onCancellationRequested: noopEmitter.event }),
    createTextEditorDecorationType: () => new Disposable(),
    createTerminal: () => ({ show: () => {}, sendText: () => {}, dispose: () => {} }),
    tabGroups: { all: [], activeTabGroup: { tabs: [] }, onDidChangeTabs: noopEmitter.event, onDidChangeTabGroups: noopEmitter.event },
    registerCustomEditorProvider: (viewType) => {
      log("info", `Registered custom editor: ${viewType}`);
      return new Disposable();
    },
    registerWebviewViewProvider: (viewId, provider) => {
      webviewProviders.set(viewId, provider);
      log("info", `Registered WebviewViewProvider: ${viewId}`);
      // Immediately resolve Antigravity's panel webview so its HTML is live on 127.0.0.1!
      const mockWebview = {
        options: {},
        cspSource: `http://127.0.0.1:${webviewPort}`,
        asWebviewUri: (u) => `http://127.0.0.1:${webviewPort}/extfile/${encodeURIComponent(u.fsPath || u.path || String(u))}`,
        onDidReceiveMessage: webviewReceiveEmitter.event,
        postMessage: async (m) => { pendingOutboundMessages.push(m); return true; },
        get html() { return latestWebviewHtml; },
        set html(val) {
          latestWebviewHtml = String(val || "");
          webviewHtmlVersion++;
          sendJson({
            jsonrpc: "2.0",
            method: "exthost/webviewReady",
            params: { viewId, url: `http://127.0.0.1:${webviewPort}/`, htmlBytes: latestWebviewHtml.length },
          });
        },
      };
      const mockView = {
        viewType: viewId,
        webview: mockWebview,
        visible: true,
        show: () => {},
        onDidDispose: noopEmitter.event,
        onDidChangeVisibility: noopEmitter.event,
      };
      try {
        Promise.resolve(provider.resolveWebviewView(mockView, {}, { isCancellationRequested: false, onCancellationRequested: noopEmitter.event })).catch((e) => log("warn", `resolveWebviewView(${viewId}): ${e}`));
      } catch (e) {
        log("warn", `resolveWebviewView(${viewId}): ${e}`);
      }
      return new Disposable(() => webviewProviders.delete(viewId));
    },
    createWebviewPanel: (viewType, title) => {
      const webview = {
        options: {},
        cspSource: `http://127.0.0.1:${webviewPort}`,
        asWebviewUri: (u) => `http://127.0.0.1:${webviewPort}/extfile/${encodeURIComponent(u.fsPath || u.path || String(u))}`,
        onDidReceiveMessage: webviewReceiveEmitter.event,
        postMessage: async (m) => { pendingOutboundMessages.push(m); return true; },
        get html() { return latestWebviewHtml; },
        set html(val) { latestWebviewHtml = String(val || ""); },
      };
      return { viewType, title, webview, reveal: () => {}, dispose: () => {}, onDidDispose: noopEmitter.event };
    },
  }, {
    get(target, prop) {
      if (prop in target) return target[prop];
      if (typeof prop === "string" && prop.startsWith("register")) return () => new Disposable();
      if (typeof prop === "string" && prop.startsWith("onDid")) return noopEmitter.event;
      return undefined;
    },
  }),
  comments: {
    createCommentController: () => ({
      commentingRangeProvider: undefined,
      options: {},
      createCommentThread: () => ({ dispose: () => {} }),
      dispose: () => {},
    }),
  },
  commands: {
    registerCommand: (id, cb) => { commands.set(id, cb); return new Disposable(() => commands.delete(id)); },
    executeCommand: async (id, ...args) => (commands.has(id) ? await commands.get(id)(...args) : undefined),
    getCommands: async () => Array.from(commands.keys()),
  },
  languages: new Proxy({
    registerCompletionItemProvider: () => new Disposable(),
    registerHoverProvider: () => new Disposable(),
    registerCodeActionsProvider: () => new Disposable(),
    createDiagnosticCollection: () => ({ set: () => {}, delete: () => {}, clear: () => {}, dispose: () => {} }),
  }, {
    get(target, prop) {
      if (prop in target) return target[prop];
      if (typeof prop === "string" && prop.startsWith("register")) return () => new Disposable();
      if (typeof prop === "string" && prop.startsWith("onDid")) return noopEmitter.event;
      return undefined;
    },
  }),
};

const origLoad = Module._load;
Module._load = function (request, parent, isMain) {
  if (request === "vscode") return vscodeShim;
  return origLoad.apply(this, arguments);
};

async function activateExtension(extDir) {
  const pkgPath = path.join(extDir, "package.json");
  if (!fs.existsSync(pkgPath)) return { ok: false, error: "Missing package.json" };
  const pkg = JSON.parse(fs.readFileSync(pkgPath, "utf8"));
  const id = `${pkg.publisher}.${pkg.name}`;
  if (!pkg.main) return { ok: true, id, note: "Declarative extension" };
  const entry = path.resolve(extDir, pkg.main);
  const store = new Map();
  const storageDir = path.join(os.homedir(), ".config/nuxcode/ext_storage", id);
  fs.mkdirSync(storageDir, { recursive: true });
  const ctx = {
    subscriptions: [],
    extensionPath: extDir,
    extensionUri: makeUri(extDir),
    extensionMode: 1,
    storagePath: storageDir,
    globalStoragePath: storageDir,
    storageUri: makeUri(storageDir),
    globalStorageUri: makeUri(storageDir),
    logPath: storageDir,
    logUri: makeUri(storageDir),
    extension: { id, extensionUri: makeUri(extDir), extensionPath: extDir, packageJSON: pkg, isActive: true },
    globalState: { get: (k, d) => (store.has(k) ? store.get(k) : d), update: async (k, v) => store.set(k, v), keys: () => Array.from(store.keys()), setKeysForSync: () => {} },
    workspaceState: { get: (k, d) => (store.has(k) ? store.get(k) : d), update: async (k, v) => store.set(k, v), keys: () => Array.from(store.keys()) },
    secrets: { get: async () => undefined, store: async () => {}, delete: async () => {}, onDidChange: noopEmitter.event },
    asAbsolutePath: (rel) => path.join(extDir, rel),
  };
  try {
    const mod = require(entry);
    if (typeof mod.activate === "function") {
      await Promise.race([
        Promise.resolve(mod.activate(ctx)),
        new Promise((r) => setTimeout(r, 4000)),
      ]);
    }
    return { ok: true, id, version: pkg.version, webviewUrl: `http://127.0.0.1:${webviewPort}/`, commands: commands.size, webviews: Array.from(webviewProviders.keys()) };
  } catch (err) {
    return { ok: false, id, error: String(err) };
  }
}

const rl = readline.createInterface({ input: process.stdin, crlfDelay: Infinity });
rl.on("line", async (line) => {
  const trimmed = line.trim();
  if (!trimmed) return;
  try {
    const { id, method, params } = JSON.parse(trimmed);
    let result = null;
    if (method === "activateExtension") {
      result = await activateExtension(params.dir);
    } else if (method === "setWorkspace") {
      activeWorkspace = params.path || activeWorkspace;
      result = { workspace: activeWorkspace };
    } else if (method === "postToWebview") {
      webviewReceiveEmitter.fire(params.msg);
      result = { ok: true };
    }
    if (id !== undefined) sendJson({ jsonrpc: "2.0", id, result });
  } catch (e) {
    log("error", String(e));
  }
});
