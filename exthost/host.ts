// NuxCode Extension Host — Bun / Node.js JSON-RPC stdio bridge + vscode API shim
// Inspired by VS Code Extension Host & vsrustium architecture.
import * as fs from "fs";
import * as path from "path";
import * as readline from "readline";
import Module from "module";

type Listener<T> = (e: T) => any;

class EventEmitter<T = any> {
  private listeners: Listener<T>[] = [];
  event = (listener: Listener<T>) => {
    this.listeners.push(listener);
    return {
      dispose: () => {
        this.listeners = this.listeners.filter((l) => l !== listener);
      },
    };
  };
  fire(data: T) {
    for (const l of this.listeners) {
      try {
        l(data);
      } catch (err) {
        sendNotification("exthost/log", { level: "error", message: String(err) });
      }
    }
  }
  dispose() {
    this.listeners = [];
  }
}

const commands = new Map<string, (...args: any[]) => any>();
const webviewProviders = new Map<string, any>();
let activeWorkspace = process.env.NUXCODE_WORKSPACE || process.cwd();

function sendJson(obj: any) {
  process.stdout.write(JSON.stringify(obj) + "\n");
}

function sendNotification(method: string, params: any) {
  sendJson({ jsonrpc: "2.0", method, params });
}

const vscodeShim: any = {
  version: "1.95.0",
  EventEmitter,
  Disposable: class Disposable {
    constructor(private fn: () => void) {}
    dispose() {
      this.fn?.();
    }
  },
  Uri: {
    file: (p: string) => ({ scheme: "file", fsPath: p, path: p, toString: () => `file://${p}` }),
    parse: (s: string) => ({ scheme: "file", fsPath: s.replace(/^file:\/\//, ""), path: s, toString: () => s }),
    joinPath: (base: any, ...segs: string[]) => {
      const joined = path.join(base.fsPath || base.path || "", ...segs);
      return { scheme: "file", fsPath: joined, path: joined, toString: () => `file://${joined}` };
    },
  },
  env: {
    appName: "NuxCode",
    language: "en",
    uriScheme: "nuxcode",
    clipboard: {
      writeText: async (text: string) => {
        sendNotification("exthost/clipboardWrite", { text });
      },
    },
  },
  workspace: {
    get workspaceFolders() {
      return [{ uri: vscodeShim.Uri.file(activeWorkspace), name: path.basename(activeWorkspace), index: 0 }];
    },
    getConfiguration: () => ({
      get: (_k: string, def?: any) => def,
      update: async () => {},
      has: () => false,
    }),
    onDidChangeTextDocument: new EventEmitter().event,
    onDidSaveTextDocument: new EventEmitter().event,
    onDidOpenTextDocument: new EventEmitter().event,
  },
  window: {
    showInformationMessage: (msg: string) => {
      sendNotification("exthost/toast", { level: "info", message: msg });
      return Promise.resolve(undefined);
    },
    showWarningMessage: (msg: string) => {
      sendNotification("exthost/toast", { level: "warn", message: msg });
      return Promise.resolve(undefined);
    },
    showErrorMessage: (msg: string) => {
      sendNotification("exthost/toast", { level: "error", message: msg });
      return Promise.resolve(undefined);
    },
    createOutputChannel: (name: string) => ({
      name,
      append: (v: string) => sendNotification("exthost/log", { channel: name, message: v }),
      appendLine: (v: string) => sendNotification("exthost/log", { channel: name, message: v }),
      show: () => {},
      dispose: () => {},
    }),
    registerWebviewViewProvider: (viewId: string, provider: any) => {
      webviewProviders.set(viewId, provider);
      sendNotification("exthost/webviewRegistered", { viewId });
      return { dispose: () => webviewProviders.delete(viewId) };
    },
    createWebviewPanel: (viewType: string, title: string) => {
      const onDidReceive = new EventEmitter();
      sendNotification("exthost/webviewPanelCreated", { viewType, title });
      return {
        viewType,
        title,
        webview: {
          html: "",
          options: {},
          onDidReceiveMessage: onDidReceive.event,
          postMessage: async (msg: any) => {
            sendNotification("exthost/webviewPostMessage", { viewType, msg });
            return true;
          },
          asWebviewUri: (u: any) => u,
        },
        dispose: () => {},
      };
    },
  },
  commands: {
    registerCommand: (id: string, cb: (...args: any[]) => any) => {
      commands.set(id, cb);
      return { dispose: () => commands.delete(id) };
    },
    executeCommand: async (id: string, ...args: any[]) => {
      const fn = commands.get(id);
      if (fn) return await fn(...args);
      return undefined;
    },
  },
  languages: {
    registerCompletionItemProvider: () => ({ dispose: () => {} }),
    registerHoverProvider: () => ({ dispose: () => {} }),
    createDiagnosticCollection: (name: string) => ({
      name,
      set: () => {},
      clear: () => {},
      dispose: () => {},
    }),
  },
};

// Intercept require("vscode") so real VSIX extensions receive our shim
const origLoad = (Module as any)._load;
(Module as any)._load = function (request: string, parent: any, isMain: boolean) {
  if (request === "vscode") return vscodeShim;
  return origLoad.apply(this, arguments);
};

async function activateExtension(extDir: string) {
  const pkgPath = path.join(extDir, "package.json");
  if (!fs.existsSync(pkgPath)) return { ok: false, error: "Missing package.json" };
  const pkg = JSON.parse(fs.readFileSync(pkgPath, "utf8"));
  if (!pkg.main) return { ok: true, id: `${pkg.publisher}.${pkg.name}`, note: "Declarative extension (no JS entrypoint)" };
  const entry = path.resolve(extDir, pkg.main);
  try {
    const mod = require(entry);
    if (typeof mod.activate === "function") {
      await mod.activate({
        subscriptions: [],
        extensionPath: extDir,
        extensionUri: vscodeShim.Uri.file(extDir),
        globalState: { get: () => undefined, update: async () => {} },
        workspaceState: { get: () => undefined, update: async () => {} },
      });
    }
    return { ok: true, id: `${pkg.publisher}.${pkg.name}` };
  } catch (err) {
    return { ok: false, id: `${pkg.publisher}.${pkg.name}`, error: String(err) };
  }
}

const rl = readline.createInterface({ input: process.stdin, crlfDelay: Infinity });
rl.on("line", async (line) => {
  const trimmed = line.trim();
  if (!trimmed) return;
  try {
    const req = JSON.parse(trimmed);
    const { id, method, params } = req;
    let result: any = null;
    if (method === "ping") {
      result = { status: "ready", runtime: typeof (globalThis as any).Bun !== "undefined" ? "bun" : "node" };
    } else if (method === "setWorkspace") {
      activeWorkspace = params?.path || activeWorkspace;
      result = { workspace: activeWorkspace };
    } else if (method === "activateExtension") {
      result = await activateExtension(params?.dir || "");
    } else if (method === "executeCommand") {
      result = await vscodeShim.commands.executeCommand(params?.command, ...(params?.args || []));
    }
    if (id !== undefined) sendJson({ jsonrpc: "2.0", id, result });
  } catch (err) {
    sendNotification("exthost/log", { level: "error", message: String(err) });
  }
});

sendNotification("exthost/ready", { runtime: typeof (globalThis as any).Bun !== "undefined" ? "bun" : "node" });
