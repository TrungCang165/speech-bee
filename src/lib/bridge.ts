/** Unified transport bridge: talks to Tauri IPC in desktop mode or Axum HTTP/SSE in self-hosted web mode. */
import { getVersion as tauriGetVersion } from "@tauri-apps/api/app";
import { Channel, convertFileSrc, invoke as tauriInvoke } from "@tauri-apps/api/core";
import { listen as tauriListen } from "@tauri-apps/api/event";
import { toast } from "sonner";
import type { Settings } from "@/lib/settings";

export const isTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
export const isWeb = !isTauri;

export interface BootstrapInfo {
  version: string;
  authRequired: boolean;
  authenticated: boolean;
  serverOs: string;
  dataFolder: string;
  settings: Settings | null;
}

let cachedBootstrap: BootstrapInfo | null = null;
const authListeners = new Set<() => void>();

export function onAuthRequired(listener: () => void): () => void {
  authListeners.add(listener);
  return () => authListeners.delete(listener);
}

function notifyAuthRequired() {
  for (const listener of authListeners) listener();
}

export async function fetchBootstrap(): Promise<BootstrapInfo> {
  const res = await fetch("/api/bootstrap", { credentials: "same-origin" });
  if (!res.ok) throw new Error(`Không kết nối được tới máy chủ Speech Bee (HTTP ${res.status}).`);
  const info = (await res.json()) as BootstrapInfo;
  cachedBootstrap = info;
  if (info.settings) {
    window.__SPEECH_BEE_SETTINGS__ = info.settings;
  }
  return info;
}

export function getCachedBootstrap(): BootstrapInfo | null {
  return cachedBootstrap;
}

export async function loginWithToken(token: string): Promise<void> {
  const res = await fetch("/api/auth/login", {
    method: "POST",
    credentials: "same-origin",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ token }),
  });
  if (!res.ok) {
    const data = await res.json().catch(() => null);
    throw new Error(data?.error ?? "Mã truy cập không đúng.");
  }
}

export async function logoutToken(): Promise<void> {
  await fetch("/api/auth/logout", { method: "POST", credentials: "same-origin" });
}

async function readError(res: Response): Promise<string> {
  const text = await res.text().catch(() => "");
  try {
    const parsed = JSON.parse(text);
    if (typeof parsed?.error === "string") return parsed.error;
  } catch {
    // Plain text error body
  }
  return text || `Lỗi máy chủ (HTTP ${res.status})`;
}

/** Invokes a non-streaming Rust command over Tauri IPC or HTTP POST `/api/invoke/{cmd}`. */
export async function invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  if (isTauri) {
    return tauriInvoke<T>(cmd, args);
  }
  const res = await fetch(`/api/invoke/${encodeURIComponent(cmd)}`, {
    method: "POST",
    credentials: "same-origin",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(args ?? {}),
  });
  if (res.status === 401) {
    notifyAuthRequired();
    throw new Error(await readError(res));
  }
  if (!res.ok) {
    throw new Error(await readError(res));
  }
  const text = await res.text();
  if (!text) return undefined as T;
  return JSON.parse(text) as T;
}

/** Invokes a streaming Rust command using Tauri `Channel` in desktop mode or NDJSON streaming in web mode. */
export async function invokeStream<T, P>(
  cmd: string,
  args: Record<string, unknown>,
  onProgress: (progress: P) => void,
): Promise<T> {
  if (isTauri) {
    const channel = new Channel<P>();
    channel.onmessage = onProgress;
    return tauriInvoke<T>(cmd, { ...args, onProgress: channel });
  }
  const res = await fetch(`/api/stream/${encodeURIComponent(cmd)}`, {
    method: "POST",
    credentials: "same-origin",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(args),
  });
  if (res.status === 401) {
    notifyAuthRequired();
    throw new Error(await readError(res));
  }
  if (!res.ok) {
    throw new Error(await readError(res));
  }
  if (!res.body) {
    throw new Error("Máy chủ không trả về luồng dữ liệu.");
  }

  const reader = res.body.getReader();
  const decoder = new TextDecoder();
  let buffer = "";
  let settled = false;
  let finalResult: T | undefined;

  const handleLine = (raw: string) => {
    const line = raw.trim();
    if (!line) return;
    const msg = JSON.parse(line) as { progress?: P; result?: T; error?: string; ping?: boolean };
    if (msg.ping) return;
    if ("progress" in msg && msg.progress !== undefined) {
      onProgress(msg.progress);
    } else if ("error" in msg && typeof msg.error === "string") {
      throw new Error(msg.error);
    } else if ("result" in msg) {
      settled = true;
      finalResult = msg.result as T;
    }
  };

  while (true) {
    const { done, value } = await reader.read();
    if (done) break;
    buffer += decoder.decode(value, { stream: true });
    let newline = buffer.indexOf("\n");
    while (newline !== -1) {
      const line = buffer.slice(0, newline);
      buffer = buffer.slice(newline + 1);
      handleLine(line);
      newline = buffer.indexOf("\n");
    }
  }
  if (buffer.trim()) {
    handleLine(buffer);
  }
  if (!settled) {
    throw new Error("Kết nối tới máy chủ bị ngắt trước khi hoàn thành.");
  }
  return finalResult as T;
}

/** Converts a local/server file path to a playable URL. */
export function mediaUrl(path: string): string {
  if (isTauri) return convertFileSrc(path);
  return `/api/media?path=${encodeURIComponent(path)}`;
}

// Shared SSE connection for web mode events (`dubbing-queue`, `dubbing-queue-progress`).
let sharedEvents: EventSource | null = null;
const eventHandlers = new Map<string, Set<(payload: unknown) => void>>();

function ensureEventSource(): EventSource {
  if (!sharedEvents) {
    sharedEvents = new EventSource("/api/events", { withCredentials: true });
    for (const eventName of eventHandlers.keys()) {
      attachSseEvent(sharedEvents, eventName);
    }
  }
  return sharedEvents;
}

const attachedSseEvents = new WeakMap<EventSource, Set<string>>();

function attachSseEvent(source: EventSource, eventName: string) {
  let set = attachedSseEvents.get(source);
  if (!set) {
    set = new Set();
    attachedSseEvents.set(source, set);
  }
  if (set.has(eventName)) return;
  set.add(eventName);
  source.addEventListener(eventName, (ev) => {
    const raw = (ev as MessageEvent).data;
    try {
      const payload = JSON.parse(raw);
      const listeners = eventHandlers.get(eventName);
      if (listeners) {
        for (const fn of listeners) fn(payload);
      }
    } catch {
      // Ignore malformed frames
    }
  });
}

/** Listens for backend-pushed events via Tauri event bus or Web SSE `/api/events`. */
export async function listenEvent<T>(eventName: string, handler: (payload: T) => void): Promise<() => void> {
  if (isTauri) {
    return tauriListen<T>(eventName, ({ payload }) => handler(payload));
  }
  let set = eventHandlers.get(eventName);
  if (!set) {
    set = new Set();
    eventHandlers.set(eventName, set);
  }
  const wrapped = (payload: unknown) => handler(payload as T);
  set.add(wrapped);
  const source = ensureEventSource();
  attachSseEvent(source, eventName);
  return () => {
    set?.delete(wrapped);
  };
}

export async function getAppVersion(): Promise<string> {
  if (isTauri) return tauriGetVersion();
  if (cachedBootstrap) return cachedBootstrap.version;
  try {
    return (await fetchBootstrap()).version;
  } catch {
    return "0.9.0";
  }
}

/** Uploads one or more browser `File` objects to the Speech Bee server and returns their server-side paths. */
export function uploadFiles(files: File[], showToast = true): Promise<string[]> {
  if (files.length === 0) return Promise.resolve([]);
  const totalSize = files.reduce((sum, f) => sum + f.size, 0);
  const showProgress = showToast && totalSize > 2 * 1024 * 1024;
  const toastId = showProgress ? toast.loading(`Đang tải ${files.length > 1 ? `${files.length} tệp` : files[0].name} lên máy chủ (0%)…`) : undefined;

  return new Promise((resolve, reject) => {
    const form = new FormData();
    for (const file of files) {
      form.append("file", file, file.name);
    }
    const xhr = new XMLHttpRequest();
    xhr.open("POST", "/api/upload");
    xhr.withCredentials = true;

    xhr.upload.onprogress = (ev) => {
      if (toastId !== undefined && ev.lengthComputable && ev.total > 0) {
        const pct = Math.min(99, Math.round((ev.loaded / ev.total) * 100));
        toast.loading(`Đang tải ${files.length > 1 ? `${files.length} tệp` : files[0].name} lên máy chủ (${pct}%)…`, { id: toastId });
      }
    };

    xhr.onload = () => {
      if (toastId !== undefined) toast.dismiss(toastId);
      if (xhr.status === 401) {
        notifyAuthRequired();
        reject(new Error("Cần nhập mã truy cập để tải tệp lên."));
        return;
      }
      if (xhr.status < 200 || xhr.status >= 300) {
        try {
          const err = JSON.parse(xhr.responseText);
          reject(new Error(err?.error ?? `Không tải được tệp lên (HTTP ${xhr.status}).`));
        } catch {
          reject(new Error(`Không tải được tệp lên (HTTP ${xhr.status}).`));
        }
        return;
      }
      try {
        const data = JSON.parse(xhr.responseText) as { files: { path: string }[] };
        resolve(data.files.map((f) => f.path));
      } catch {
        reject(new Error("Phản hồi tải lên không hợp lệ."));
      }
    };

    xhr.onerror = () => {
      if (toastId !== undefined) toast.dismiss(toastId);
      reject(new Error("Mất kết nối khi đang tải tệp lên máy chủ."));
    };

    xhr.send(form);
  });
}

/** Opens the browser's native file picker and returns the chosen `File` objects. */
export function pickBrowserFiles({ extensions, multiple = false }: { extensions?: string[]; multiple?: boolean }): Promise<File[]> {
  return new Promise((resolve) => {
    const input = document.createElement("input");
    input.type = "file";
    input.multiple = multiple;
    if (extensions && extensions.length > 0) {
      input.accept = extensions.map((ext) => `.${ext.replace(/^\./, "")}`).join(",");
    }
    let done = false;
    const finish = (files: File[]) => {
      if (done) return;
      done = true;
      resolve(files);
    };
    input.addEventListener("change", () => finish(Array.from(input.files ?? [])));
    input.addEventListener("cancel", () => finish([]));
    input.click();
  });
}

// ============================================================================
// Server File & Folder Picker modal bridge
// ============================================================================

export interface ServerFsEntry {
  name: string;
  path: string;
  isDir: boolean;
  size: number;
}

export interface ServerFsList {
  path: string;
  parent: string | null;
  roots: string[];
  entries: ServerFsEntry[];
}

export async function listServerFs({
  path = "",
  extensions = [],
  dirsOnly = false,
}: {
  path?: string;
  extensions?: string[];
  dirsOnly?: boolean;
}): Promise<ServerFsList> {
  const params = new URLSearchParams();
  if (path) params.set("path", path);
  if (extensions.length > 0) params.set("extensions", extensions.join(","));
  if (dirsOnly) params.set("dirs_only", "true");
  const res = await fetch(`/api/fs/list?${params.toString()}`, { credentials: "same-origin" });
  if (res.status === 401) {
    notifyAuthRequired();
    throw new Error(await readError(res));
  }
  if (!res.ok) throw new Error(await readError(res));
  return (await res.json()) as ServerFsList;
}

export interface ServerPickRequest {
  title: string;
  extensions?: string[];
  multiple?: boolean;
  directory?: boolean;
  initialPath?: string;
}

type ServerPickHandler = (req: ServerPickRequest) => Promise<string[] | null>;
let serverPickHandler: ServerPickHandler | null = null;

export function registerServerPicker(handler: ServerPickHandler | null) {
  serverPickHandler = handler;
}

export async function pickFromServer(req: ServerPickRequest): Promise<string[] | null> {
  if (!serverPickHandler) {
    throw new Error("Trình duyệt tệp trên máy chủ chưa sẵn sàng.");
  }
  return serverPickHandler(req);
}

// ============================================================================
// Web downloads & in-browser video player modal bridge
// ============================================================================

export function downloadBlob(content: string, fileName: string, mime = "text/plain;charset=utf-8") {
  const blob = new Blob([content], { type: mime });
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = fileName;
  document.body.appendChild(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 5_000);
}

export function triggerDownloadUrl(url: string, fileName?: string) {
  const a = document.createElement("a");
  a.href = url;
  if (fileName) a.download = fileName;
  a.rel = "noopener";
  document.body.appendChild(a);
  a.click();
  a.remove();
}

export function dubbedVideoUrl(id: string, download = false): string {
  return `/api/dubbing/${encodeURIComponent(id)}/video${download ? "?download=1" : ""}`;
}

export function dubbedSubtitlesUrl(id: string): string {
  return `/api/dubbing/${encodeURIComponent(id)}/subtitles`;
}

type WebVideoPlayerHandler = (id: string) => void;
let videoPlayerHandler: WebVideoPlayerHandler | null = null;

export function registerWebVideoPlayer(handler: WebVideoPlayerHandler | null) {
  videoPlayerHandler = handler;
}

export function openWebVideoPlayer(id: string) {
  if (videoPlayerHandler) {
    videoPlayerHandler(id);
  } else {
    window.open(dubbedVideoUrl(id), "_blank", "noopener");
  }
}
