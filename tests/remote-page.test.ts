import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import vm from "node:vm";

const root = join(import.meta.dir, "..");
const html = readFileSync(join(root, "src-tauri/src/remote_page.html"), "utf8");
const scriptMatch = /<script>([\s\S]*?)<\/script>/.exec(html);
if (!scriptMatch) {
  throw new Error("Could not find inline <script> in src-tauri/src/remote_page.html");
}
const pageScript = scriptMatch[1];
/** Every id in the page's own markup, so the fake page has the elements the real one does. */
const markupIds = [...html.slice(0, scriptMatch.index).matchAll(/\sid="([^"]+)"/g)].map((match) => match[1]!);

type MockElement = {
  nodeType: number;
  tag: string;
  id: string;
  className: string;
  textContent: string;
  style: Record<string, string>;
  dataset: Record<string, string>;
  attrs: Record<string, string>;
  children: unknown[];
  childNodes: unknown[];
  scrollTop: number;
  scrollHeight: number;
  clientHeight: number;
  onclick: ((e?: unknown) => void) | null;
  setAttribute: (k: string, v: string) => void;
  append: (...kids: unknown[]) => void;
  replaceChildren: (...kids: unknown[]) => void;
  addEventListener: (event: string, fn: (...args: unknown[]) => void) => void;
  querySelectorAll: (selector: string) => MockElement[];
};

function makeEl(tag: string, id = ""): MockElement {
  const node: MockElement = {
    nodeType: 1,
    tag,
    id,
    className: "",
    textContent: "",
    style: {},
    dataset: {},
    attrs: {},
    children: [],
    childNodes: [],
    scrollTop: 0,
    scrollHeight: 0,
    clientHeight: 0,
    onclick: null,
    setAttribute(k, v) {
      this.attrs[k] = v;
    },
    append(...kids) {
      this.children.push(...kids);
      this.childNodes = this.children;
    },
    replaceChildren(...kids) {
      this.children = [...kids];
      this.childNodes = this.children;
    },
    addEventListener() {},
    querySelectorAll() {
      return [];
    },
  };
  return node;
}

type FetchCall = { path: string; headers: Record<string, string> };

function runPage(opts: {
  hash?: string;
  storedToken?: string;
  blockStorage?: boolean;
  fetchImpl?: (path: string, init?: { headers?: Record<string, string> }) => Promise<{
    status: number;
    ok: boolean;
    json: () => Promise<unknown>;
  }>;
}) {
  const storage = new Map<string, string>();
  if (opts.storedToken) storage.set("valoutils-remote-token", opts.storedToken);

  const localStorage = opts.blockStorage
    ? {
        getItem() {
          throw new Error("storage blocked");
        },
        setItem() {
          throw new Error("storage blocked");
        },
        removeItem() {
          throw new Error("storage blocked");
        },
      }
    : {
        getItem: (k: string) => storage.get(k) ?? null,
        setItem: (k: string, v: string) => {
          storage.set(k, String(v));
        },
        removeItem: (k: string) => {
          storage.delete(k);
        },
      };

  const location = {
    pathname: "/",
    search: "",
    hash: opts.hash ?? "",
  };

  const replaceStateCalls: string[] = [];
  const history = {
    replaceState(_state: unknown, _unused: string, url: string) {
      replaceStateCalls.push(url);
      const hashIdx = url.indexOf("#");
      location.hash = hashIdx >= 0 ? url.slice(hashIdx) : "";
    },
  };

  const elements = new Map<string, MockElement>(markupIds.map((id) => [id, makeEl("div", id)]));
  const classes = new Set<string>();
  const windowListeners = new Map<string, Array<() => void>>();

  const document = {
    hidden: false,
    activeElement: null,
    // The server stamps the app's language here before serving the page.
    documentElement: { lang: "en" },
    body: {
      classList: {
        contains: (c: string) => classes.has(c),
        toggle: (c: string, force?: boolean) => {
          const next = force === undefined ? !classes.has(c) : force;
          if (next) classes.add(c);
          else classes.delete(c);
          return next;
        },
      },
    },
    getElementById: (id: string) => elements.get(id) ?? null,
    createElement: (tag: string) => makeEl(tag),
    createElementNS: (_namespace: string, tag: string) => makeEl(tag),
    addEventListener() {},
  };

  const fetchCalls: FetchCall[] = [];
  const fetch = async (path: string, init?: { headers?: Record<string, string> }) => {
    fetchCalls.push({ path, headers: init?.headers ?? {} });
    if (opts.fetchImpl) return opts.fetchImpl(path, init);
    return {
      status: 200,
      ok: true,
      json: async () => ({
        success: true,
        rooms: { party: null, team: null, all: null },
        friends: [],
      }),
    };
  };

  const context: Record<string, unknown> = {
    document,
    location,
    history,
    localStorage,
    fetch,
    setTimeout: () => 0,
    clearTimeout: () => {},
    navigator: {},
    confirm: () => false,
    addEventListener(event: string, fn: () => void) {
      const list = windowListeners.get(event) ?? [];
      list.push(fn);
      windowListeners.set(event, list);
    },
  };
  context.window = context;

  vm.runInNewContext(pageScript, context);

  return {
    context,
    location,
    storage,
    replaceStateCalls,
    fetchCalls,
    fireWindowEvent(event: string) {
      for (const fn of windowListeners.get(event) ?? []) fn();
    },
  };
}

describe("remote_page.html QR token handling", () => {
  test("keeps #t=<token> in the URL on load so Open in Browser preserves pairing", async () => {
    const env = runPage({ hash: "#t=abcDEF123_-" });
    await Bun.sleep(0);

    expect(env.location.hash).toBe("#t=abcDEF123_-");
    expect(env.replaceStateCalls).toEqual([]);
    expect(env.storage.get("valoutils-remote-token")).toBe("abcDEF123_-");
    expect(env.fetchCalls.some((c) => c.path === "/api/state")).toBe(true);
    expect(env.fetchCalls[0]?.headers.Authorization).toBe("Bearer abcDEF123_-");
  });

  test("still authenticates from #t=<token> when localStorage is blocked", async () => {
    const env = runPage({ hash: "#t=privateModeToken_1", blockStorage: true });
    await Bun.sleep(0);

    expect(env.location.hash).toBe("#t=privateModeToken_1");
    expect(env.fetchCalls.some((c) => c.path === "/api/state")).toBe(true);
    expect(env.fetchCalls[0]?.headers.Authorization).toBe("Bearer privateModeToken_1");
  });

  test("falls back to stored token when opening bare / without hash", async () => {
    const env = runPage({ hash: "", storedToken: "savedToken_99" });
    await Bun.sleep(0);

    expect(env.fetchCalls.some((c) => c.path === "/api/state")).toBe(true);
    expect(env.fetchCalls[0]?.headers.Authorization).toBe("Bearer savedToken_99");
  });

  test("clears stored token and removes stale #t=<token> from URL on 401", async () => {
    let resolveFetch: (() => void) | null = null;
    const gate = new Promise<void>((resolve) => {
      resolveFetch = resolve;
    });
    const env = runPage({
      hash: "#t=revokedToken",
      fetchImpl: async () => {
        await gate;
        return {
          status: 401,
          ok: false,
          json: async () => ({ success: false, code: "unauthorized" }),
        };
      },
    });
    await Bun.sleep(0);

    // Token stays in the URL until the server actually rejects it with 401.
    expect(env.location.hash).toBe("#t=revokedToken");
    expect(env.replaceStateCalls).toEqual([]);

    resolveFetch?.();
    await Bun.sleep(0);

    expect(env.storage.has("valoutils-remote-token")).toBe(false);
    expect(env.location.hash).toBe("");
    expect(env.replaceStateCalls).toEqual(["/"]);
  });

  test("in All chat allies sit on your side, enemies on the other", async () => {
    const env = runPage({ hash: "" });
    const line = (side: string, you = false) => ({ text: "gg", time: "2026-01-01T10:00:00Z", from: side, side, you });
    const classes = (tagSides: boolean) => {
      env.context.lines = [line("ally", true), line("ally"), line("enemy")];
      const box = vm.runInContext(`thread(lines, ${tagSides})`, env.context) as MockElement;
      return box.children.map((child) => (child as MockElement).attrs.class ?? (child as MockElement).className).filter((name) => name?.startsWith("msg"));
    };
    expect(classes(true)).toEqual(["msg you", "msg ally", "msg"]);
    // Team and party chat are all allies, so only your own lines move.
    expect(classes(false)).toEqual(["msg you", "msg", "msg"]);
  });

  test("picks up a new token on hashchange", async () => {
    const env = runPage({ hash: "" });
    await Bun.sleep(0);
    expect(env.fetchCalls.length).toBe(0);

    env.location.hash = "#t=freshToken_42";
    env.fireWindowEvent("hashchange");
    await Bun.sleep(0);

    expect(env.storage.get("valoutils-remote-token")).toBe("freshToken_42");
    expect(env.fetchCalls.some((c) => c.headers.Authorization === "Bearer freshToken_42")).toBe(true);
  });
});
