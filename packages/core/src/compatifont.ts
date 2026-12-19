import type { FaceStyle, FontFetcher, FontNeed } from "./types.js";

/** Default immutable Compatifont CDN release base URL. */
export const DEFAULT_COMPATIFONT_CDN = "https://cdn.compatifont.com/v0.3.0";

/** Slant style of a single font file in a Compatifont catalog. */
export type CompatifontFileStyle = "normal" | "italic";

/** One font face entry in a Compatifont `catalog.json` family record. */
export interface CompatifontCatalogFile {
  readonly filename: string;
  readonly sha256: string;
  readonly weight?: number | undefined;
  readonly style?: CompatifontFileStyle | undefined;
}

/** One family record in a Compatifont `catalog.json`. */
export interface CompatifontFamily {
  readonly slug: string;
  readonly familyName: string;
  readonly files: readonly CompatifontCatalogFile[];
  readonly compatibleWith: readonly { readonly familyName: string }[];
  readonly standsInFor: readonly string[];
}

/** Validated Compatifont `catalog.json` document. */
export interface CompatifontCatalog {
  readonly baseUrl?: string | undefined;
  readonly families: readonly CompatifontFamily[];
}

/** A resolved file from a Compatifont catalog ready to fetch. */
export interface CompatifontResolvedFile {
  readonly slug: string;
  readonly filename: string;
  readonly sha256: string;
}

/** Options for {@link fetchVerifiedCompatifontBytes}. */
export interface FetchCompatifontBytesOptions {
  readonly verifySha256?: boolean;
  readonly signal?: AbortSignal;
  readonly fetch?: typeof globalThis.fetch;
}

/** Options for {@link fetchCompatifontCatalog}. */
export interface FetchCompatifontCatalogOptions {
  readonly signal?: AbortSignal;
  readonly fetch?: typeof globalThis.fetch;
}

/** Options for {@link createCompatifontFetcher}. */
export interface CompatifontFetcherOptions {
  /** Base URL of a Compatifont CDN or self-hosted mirror (defaults to {@link DEFAULT_COMPATIFONT_CDN}). */
  readonly baseUrl?: string;
  /** Verify downloaded font files against catalog SHA-256 digests when Web Crypto is available. */
  readonly verifySha256?: boolean;
  /** Custom `fetch` implementation (defaults to `globalThis.fetch`). */
  readonly fetch?: typeof globalThis.fetch;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function parseCatalogFile(raw: unknown, index: number): CompatifontCatalogFile {
  if (!isRecord(raw)) {
    throw new Error(`Invalid Compatifont catalog file at index ${String(index)}`);
  }
  const { filename, sha256, weight, style } = raw;
  if (typeof filename !== "string" || filename.length === 0) {
    throw new Error(
      `Invalid Compatifont catalog filename at index ${String(index)}`,
    );
  }
  if (sha256 !== undefined && typeof sha256 !== "string") {
    throw new Error(
      `Invalid Compatifont catalog sha256 for ${filename}`,
    );
  }
  if (weight !== undefined && (typeof weight !== "number" || !Number.isInteger(weight))) {
    throw new Error(
      `Invalid Compatifont catalog weight for ${filename}`,
    );
  }
  if (style !== undefined && style !== "normal" && style !== "italic") {
    throw new Error(
      `Invalid Compatifont catalog style for ${filename}`,
    );
  }
  return {
    filename,
    sha256: sha256 ?? "",
    ...(weight !== undefined ? { weight } : {}),
    ...(style !== undefined ? { style } : {}),
  };
}

function parseCatalogFamily(raw: unknown, index: number): CompatifontFamily {
  if (!isRecord(raw)) {
    throw new Error(`Invalid Compatifont catalog family at index ${String(index)}`);
  }
  const { slug, familyName, files, compatibleWith, standsInFor } = raw;
  if (typeof slug !== "string" || slug.length === 0) {
    throw new Error(
      `Invalid Compatifont catalog family slug at index ${String(index)}`,
    );
  }
  if (typeof familyName !== "string" || familyName.length === 0) {
    throw new Error(
      `Invalid Compatifont catalog familyName for ${slug}`,
    );
  }
  if (!Array.isArray(files)) {
    throw new Error(`Invalid Compatifont catalog files list for ${slug}`);
  }
  const parsedFiles = files.map((file, fileIdx) => parseCatalogFile(file, fileIdx));

  const parsedCompat: { readonly familyName: string }[] = [];
  if (compatibleWith !== undefined) {
    if (!Array.isArray(compatibleWith)) {
      throw new Error(`Invalid Compatifont compatibleWith for ${slug}`);
    }
    for (const entry of compatibleWith) {
      if (!isRecord(entry) || typeof entry.familyName !== "string") {
        throw new Error(`Invalid Compatifont compatibleWith entry for ${slug}`);
      }
      parsedCompat.push({ familyName: entry.familyName });
    }
  }

  const parsedStandsIn: string[] = [];
  if (standsInFor !== undefined) {
    if (!Array.isArray(standsInFor)) {
      throw new Error(`Invalid Compatifont standsInFor for ${slug}`);
    }
    for (const alias of standsInFor) {
      if (typeof alias !== "string") {
        throw new Error(`Invalid Compatifont standsInFor entry for ${slug}`);
      }
      parsedStandsIn.push(alias);
    }
  }

  return {
    slug,
    familyName,
    files: parsedFiles,
    compatibleWith: parsedCompat,
    standsInFor: parsedStandsIn,
  };
}

/** Validates an untrusted `catalog.json` payload into a typed {@link CompatifontCatalog}. */
export function parseCompatifontCatalog(raw: unknown): CompatifontCatalog {
  if (!isRecord(raw)) {
    throw new Error("Invalid Compatifont catalog: expected an object");
  }
  const { baseUrl, families } = raw;
  if (baseUrl !== undefined && typeof baseUrl !== "string") {
    throw new Error("Invalid Compatifont catalog: baseUrl must be a string");
  }
  if (!Array.isArray(families)) {
    throw new Error("Invalid Compatifont catalog: families must be an array");
  }
  return {
    ...(baseUrl !== undefined ? { baseUrl } : {}),
    families: families.map((family, idx) => parseCatalogFamily(family, idx)),
  };
}

/** Normalizes a font family name for accent-insensitive, case-insensitive lookup. */
export function normalizeFamilyKey(name: string): string {
  return name
    .normalize("NFD")
    .replace(/\p{Diacritic}/gu, "")
    .trim()
    .toLowerCase();
}

/** Ordered, deduplicated family names requested by a {@link FontNeed}. */
export function needFontCandidates(
  need: Pick<FontNeed, "family" | "tried">,
): string[] {
  const names =
    need.family === null ? need.tried : [need.family, ...need.tried];
  const seen = new Set<string>();
  const out: string[] = [];
  for (const name of names) {
    const trimmed = name.trim();
    if (trimmed.length === 0) continue;
    const key = normalizeFamilyKey(trimmed);
    if (!seen.has(key)) {
      seen.add(key);
      out.push(trimmed);
    }
  }
  return out;
}

/** Builds a normalized lookup map from slugs, family names, metric-compatible targets, and aliases. */
export function buildCompatifontLookup(
  catalog: CompatifontCatalog,
): Map<string, CompatifontFamily> {
  const map = new Map<string, CompatifontFamily>();
  for (const family of catalog.families) {
    map.set(normalizeFamilyKey(family.slug), family);
    map.set(normalizeFamilyKey(family.familyName), family);
    for (const compat of family.compatibleWith) {
      map.set(normalizeFamilyKey(compat.familyName), family);
    }
    for (const alias of family.standsInFor) {
      const key = normalizeFamilyKey(alias);
      if (!map.has(key)) {
        map.set(key, family);
      }
    }
  }
  return map;
}

/** Returns the first catalog family matching a single {@link FontNeed}. */
export function resolveCompatifontFamily(
  lookup: ReadonlyMap<string, CompatifontFamily>,
  need: Pick<FontNeed, "family" | "tried">,
): CompatifontFamily | undefined {
  for (const name of needFontCandidates(need)) {
    const match = lookup.get(normalizeFamilyKey(name));
    if (match) return match;
  }
  return undefined;
}

/** Returns deduplicated catalog families matching `needs`, preserving first-seen order. */
export function resolveCompatifontFamilies(
  lookup: ReadonlyMap<string, CompatifontFamily>,
  needs: readonly Pick<FontNeed, "family" | "tried">[],
): CompatifontFamily[] {
  const chosen = new Map<string, CompatifontFamily>();
  for (const need of needs) {
    const match = resolveCompatifontFamily(lookup, need);
    if (match) chosen.set(match.slug, match);
  }
  return [...chosen.values()];
}

/**
 * Picks the file of `family` closest to `style`: matching italic slant when available, then
 * closest weight to `700` (bold) or `400` (regular).
 */
export function selectCompatifontFaceFile(
  family: CompatifontFamily,
  style: FaceStyle,
): CompatifontCatalogFile | undefined {
  const italic = style === "italic" || style === "bold-italic";
  const targetWeight = style === "bold" || style === "bold-italic" ? 700 : 400;
  const sloped = family.files.filter(
    (file) => ((file.style ?? "normal") === "italic") === italic,
  );
  let best: CompatifontCatalogFile | undefined;
  let bestDist = Infinity;
  for (const file of sloped.length > 0 ? sloped : family.files) {
    const dist = Math.abs((file.weight ?? 400) - targetWeight);
    if (!best || dist < bestDist) {
      best = file;
      bestDist = dist;
    }
  }
  return best;
}

/** Returns deduplicated per-face files needed from `lookup` for `needs`. */
export function resolveCompatifontFiles(
  lookup: ReadonlyMap<string, CompatifontFamily>,
  needs: readonly FontNeed[],
): CompatifontResolvedFile[] {
  const files = new Map<string, CompatifontResolvedFile>();
  for (const need of needs) {
    const family = resolveCompatifontFamily(lookup, need);
    if (!family) continue;
    for (const style of need.faces) {
      const file = selectCompatifontFaceFile(family, style);
      if (!file) continue;
      const key = `${family.slug}/${file.filename}`;
      if (!files.has(key)) {
        files.set(key, {
          slug: family.slug,
          filename: file.filename,
          sha256: file.sha256,
        });
      }
    }
  }
  return [...files.values()];
}

/** Builds the URL for a single font file under a Compatifont base URL. */
export function resolveCompatifontFileUrl(
  baseUrl: string,
  slug: string,
  filename: string,
): string {
  const base = baseUrl.replace(/\/+$/, "");
  return `${base}/${encodeURIComponent(slug)}/files/${encodeURIComponent(filename)}`;
}

/** Whether Web Crypto SHA-256 verification is available in the current runtime. */
export function canVerifySha256(): boolean {
  if (typeof globalThis.crypto === "undefined" || !("subtle" in globalThis.crypto)) {
    return false;
  }
  // In browsers, crypto.subtle requires a secure context; in Node.js isSecureContext is undefined.
  return globalThis.isSecureContext !== false;
}

/** Computes lowercase hex SHA-256 for a byte buffer using Web Crypto. */
export async function sha256Hex(bytes: Uint8Array | ArrayBuffer): Promise<string> {
  let buffer: ArrayBuffer;
  if (bytes instanceof ArrayBuffer) {
    buffer = bytes;
  } else {
    const copy = new Uint8Array(bytes.byteLength);
    copy.set(bytes);
    buffer = copy.buffer;
  }
  const digest = await globalThis.crypto.subtle.digest("SHA-256", buffer);
  return [...new Uint8Array(digest)]
    .map((byte) => byte.toString(16).padStart(2, "0"))
    .join("");
}

/** Fetches a font file from `url` and verifies its SHA-256 when enabled and non-empty. */
export async function fetchVerifiedCompatifontBytes(
  url: string,
  expectedSha256: string,
  options: FetchCompatifontBytesOptions = {},
): Promise<Uint8Array> {
  const fetchFn = options.fetch ?? globalThis.fetch.bind(globalThis);
  const verify = options.verifySha256 ?? canVerifySha256();
  const response = await fetchFn(
    url,
    options.signal ? { signal: options.signal } : undefined,
  );
  if (!response.ok) {
    throw new Error(`${url}: HTTP ${String(response.status)}`);
  }
  const raw = new Uint8Array(await response.arrayBuffer());
  if (verify && expectedSha256.length > 0) {
    const actual = await sha256Hex(raw);
    if (actual !== expectedSha256.toLowerCase()) {
      throw new Error(`${url}: SHA-256 mismatch`);
    }
  }
  return raw;
}

/**
 * Fetches and validates `catalog.json` from `baseUrl` (defaulting to {@link DEFAULT_COMPATIFONT_CDN}).
 * When a caller explicitly supplies a custom `baseUrl` (such as a same-origin mirror `"/fonts"`),
 * that URL is preserved rather than overridden by `catalog.baseUrl`.
 */
export async function fetchCompatifontCatalog(
  baseUrl?: string,
  options: FetchCompatifontCatalogOptions = {},
): Promise<{
  readonly base: string;
  readonly catalog: CompatifontCatalog;
  readonly lookup: Map<string, CompatifontFamily>;
}> {
  const fetchFn = options.fetch ?? globalThis.fetch.bind(globalThis);
  const root = (baseUrl ?? DEFAULT_COMPATIFONT_CDN).replace(/\/+$/, "");
  const catalogUrl = `${root}/catalog.json`;
  const response = await fetchFn(
    catalogUrl,
    options.signal ? { signal: options.signal } : undefined,
  );
  if (!response.ok) {
    throw new Error(`${catalogUrl}: HTTP ${String(response.status)}`);
  }
  const catalog = parseCompatifontCatalog((await response.json()) as unknown);
  const base =
    baseUrl !== undefined
      ? root
      : (catalog.baseUrl ?? root).replace(/\/+$/, "");
  return {
    base,
    catalog,
    lookup: buildCompatifontLookup(catalog),
  };
}

/**
 * Creates a reusable {@link FontFetcher} for {@link loadFontsFor} backed by Compatifont
 * (`https://cdn.compatifont.com/v0.3.0` by default, or a self-hosted Compatifont mirror).
 *
 * Works in both browsers and Node.js 20+ with zero runtime dependencies. Each resolved face is
 * verified against its catalog SHA-256 digest and cached in memory across documents.
 */
export function createCompatifontFetcher(
  options: CompatifontFetcherOptions = {},
): FontFetcher {
  let catalogPromise: Promise<{
    readonly base: string;
    readonly lookup: Map<string, CompatifontFamily>;
  }> | null = null;
  const fileCache = new Map<string, Promise<Uint8Array>>();

  const loadCatalog = () => {
    catalogPromise ??= fetchCompatifontCatalog(options.baseUrl, {
      ...(options.fetch ? { fetch: options.fetch } : {}),
    }).catch((err: unknown) => {
      catalogPromise = null;
      throw err;
    });
    return catalogPromise;
  };

  const fetchFile = (
    base: string,
    slug: string,
    filename: string,
    sha256: string,
  ): Promise<Uint8Array> => {
    const key = `${slug}/${filename}`;
    let pending = fileCache.get(key);
    if (!pending) {
      const url = resolveCompatifontFileUrl(base, slug, filename);
      pending = fetchVerifiedCompatifontBytes(url, sha256, {
        ...(options.verifySha256 !== undefined
          ? { verifySha256: options.verifySha256 }
          : {}),
        ...(options.fetch ? { fetch: options.fetch } : {}),
      }).catch((err: unknown) => {
        fileCache.delete(key);
        throw err;
      });
      fileCache.set(key, pending);
    }
    return pending.then((bytes) => bytes.slice());
  };

  return async (familyName: string): Promise<Uint8Array[] | null> => {
    const { base, lookup } = await loadCatalog();
    const family = lookup.get(normalizeFamilyKey(familyName));
    if (!family || family.files.length === 0) {
      return null;
    }
    return Promise.all(
      family.files.map((file) =>
        fetchFile(base, family.slug, file.filename, file.sha256),
      ),
    );
  };
}
