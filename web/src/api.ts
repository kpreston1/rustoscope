// Talks to the local rustoscope server. The CLI opens the page with
// `?token=`; it is kept in sessionStorage (per tab, per origin, and the port
// changes every run) and stripped from the address bar.
import type { ChangedSince } from "./generated/ChangedSince";
import type { FileDiff } from "./generated/FileDiff";
import type { OpenRequest } from "./generated/OpenRequest";
import type { OpenResult } from "./generated/OpenResult";
import type { PrSnapshot } from "./generated/PrSnapshot";
import type { ReviewState } from "./generated/ReviewState";
import type { Side } from "./generated/Side";
import type { SourceText } from "./generated/SourceText";

const KEY = "rustoscope-token";
const HEADER = "x-rustoscope-token";

function token(): string | null {
  const url = new URL(location.href);
  const fromUrl = url.searchParams.get("token");
  if (fromUrl) {
    try {
      sessionStorage.setItem(KEY, fromUrl);
    } catch {
      // Storage blocked: the token still works for this page load.
    }
    url.searchParams.delete("token");
    history.replaceState(null, "", url);
    cached = fromUrl;
  }
  if (cached) return cached;
  try {
    cached = sessionStorage.getItem(KEY);
  } catch {
    cached = null;
  }
  return cached;
}
let cached: string | null = null;

export class ApiError extends Error {
  constructor(
    public status: number,
    message: string,
  ) {
    super(message);
  }
}

async function call<T>(path: string, init: RequestInit = {}): Promise<T> {
  const t = token();
  const headers = new Headers(init.headers);
  if (t) headers.set(HEADER, t);
  const res = await fetch(path, { ...init, headers });
  if (!res.ok) {
    const text = await res.text();
    const hint =
      res.status === 401
        ? "Session token missing or stale. Open the URL that `rustoscope serve` printed."
        : text;
    throw new ApiError(res.status, hint);
  }
  return (await res.json()) as T;
}

const get = <T>(path: string) => call<T>(path);

export const loadGraph = () => get<PrSnapshot>("/api/graph");

export const loadSource = (path: string, side: Side) =>
  get<SourceText>(`/api/source?path=${encodeURIComponent(path)}&side=${side}`);

export const loadDiff = (path: string) =>
  get<FileDiff>(`/api/diff?path=${encodeURIComponent(path)}`);

export const openInEditor = (req: OpenRequest) =>
  call<OpenResult>("/api/open", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(req),
  });

export const loadReview = () => get<ReviewState>("/api/review");

export const setReviewed = (nodes: string[], reviewed: boolean) =>
  call<ReviewState>("/api/review", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ nodes, reviewed }),
  });

export const loadSince = (sha: string) =>
  get<ChangedSince>(`/api/since?sha=${encodeURIComponent(sha)}`);
