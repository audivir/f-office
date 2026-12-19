import {
  buildCompatifontLookup,
  canVerifySha256,
  DEFAULT_COMPATIFONT_CDN,
  fetchCompatifontCatalog,
  fetchVerifiedCompatifontBytes,
  normalizeFamilyKey,
  resolveCompatifontFamilies,
  resolveCompatifontFiles,
  resolveCompatifontFileUrl,
  selectCompatifontFaceFile,
  type CompatifontResolvedFile,
} from "@f-office/core/compatifont";
import { z } from "zod";
import { createBufferCache, type FontSource } from "./fonts.js";
import type { FontNeed } from "./protocol.js";

export { DEFAULT_COMPATIFONT_CDN };

const cdnFileSchema = z.object({
  filename: z.string(),
  sha256: z.string(),
  weight: z.number().int(),
  style: z.enum(["normal", "italic"]),
});

const cdnFamilySchema = z.object({
  slug: z.string(),
  familyName: z.string(),
  files: z.array(cdnFileSchema),
  compatibleWith: z.array(z.object({ familyName: z.string() })).default([]),
  standsInFor: z.array(z.string()).default([]),
});

export const cdnCatalogSchema = z.object({
  baseUrl: z.string().optional(),
  families: z.array(cdnFamilySchema),
});

/** A family of the font server's catalog: its folder, its name, its files and the families that
 * it stands in for. */
export type CdnFamily = z.infer<typeof cdnFamilySchema>;
/** The font server's catalog of families. */
export type CdnCatalog = z.infer<typeof cdnCatalogSchema>;

/**
 * The families of the font server whose regular faces the source fetches ahead while the page
 * is idle: Tinos CF for Times New Roman, Celeborn CF for Calibri, Arimo CF for Arial, and
 * Intos CF for Aptos. Their four regular faces of 7.1 MB come compressed as 2.3 MB.
 */
export const WARM_FAMILIES: readonly string[] = [
  "tinos-cf",
  "celeborn-cf",
  "arimo-cf",
  "intos-cf",
];

/** The families of `catalog` whose files the font server's source fetches for `needs`. */
export function cdnFamiliesFor(
  catalog: CdnCatalog,
  needs: readonly FontNeed[],
): CdnFamily[] {
  return resolveCompatifontFamilies(
    buildCompatifontLookup(catalog),
    needs,
  ) as CdnFamily[];
}

/** A file of the font server: the slug of its family, its name and its SHA-256. */
export type CdnFile = CompatifontResolvedFile;

/** The files of `catalog` that the font server's source fetches for `needs`. */
export function cdnFilesFor(
  catalog: CdnCatalog,
  needs: readonly FontNeed[],
): CdnFile[] {
  return resolveCompatifontFiles(buildCompatifontLookup(catalog), needs);
}

/**
 * Resolves a trimmed CDN base URL from a Vite environment variable (`VITE_VIEWER_FONT_CDN`),
 * returning `null` when unset or blank.
 */
export function fontCdnUrl(raw: unknown): string | null {
  if (typeof raw !== "string") {
    return null;
  }
  const trimmed = raw.trim().replace(/\/+$/, "");
  return trimmed.length > 0 ? trimmed : null;
}

/**
 * Returns the deduplicated `.ttf` URLs in `catalog` for every face of the requested family slugs
 * (defaults to {@link WARM_FAMILIES}), respecting `catalog.baseUrl` when present.
 */
export function cdnFamilyFileUrls(
  catalog: CdnCatalog,
  slugs: readonly string[] = WARM_FAMILIES,
  fallbackBase = DEFAULT_COMPATIFONT_CDN,
): string[] {
  const base = (catalog.baseUrl ?? fallbackBase).replace(/\/+$/, "");
  const lookup = buildCompatifontLookup(catalog);
  const urls = new Set<string>();
  for (const slug of slugs) {
    const family = lookup.get(normalizeFamilyKey(slug));
    if (!family) continue;
    for (const file of family.files) {
      urls.add(resolveCompatifontFileUrl(base, family.slug, file.filename));
    }
  }
  return [...urls];
}

/**
 * Fetches `catalog.json` from `baseUrl`, validates it against {@link cdnCatalogSchema}, and
 * returns the `.ttf` URLs for all faces of `slugs` (defaults to {@link WARM_FAMILIES}).
 */
export async function fetchCdnFamilyFileUrls(
  slugs: readonly string[] = WARM_FAMILIES,
  baseUrl = DEFAULT_COMPATIFONT_CDN,
): Promise<string[]> {
  const root = baseUrl.replace(/\/+$/, "");
  const res = await fetch(`${root}/catalog.json`);
  if (!res.ok) {
    throw new Error(`${root}/catalog.json: HTTP ${String(res.status)}`);
  }
  const parsed = cdnCatalogSchema.parse(await (res.json() as Promise<unknown>));
  return cdnFamilyFileUrls(parsed, slugs, root);
}

/**
 * On-demand `FontSource` backed by the immutable Compatifont CDN (`catalog.json` + verified
 * `.ttf` files). Fetches the catalog once and caches each downloaded face in memory, returning
 * fresh copies on every open because posting to the Web Worker transfers the buffers.
 */
export function compatifontCdnSource(
  baseUrl = DEFAULT_COMPATIFONT_CDN,
  verify = canVerifySha256(),
): FontSource {
  const customBase = baseUrl === DEFAULT_COMPATIFONT_CDN ? undefined : baseUrl;
  let lookupPromise: ReturnType<typeof fetchCompatifontCatalog> | null = null;
  const cache = createBufferCache<string>();

  const loadLookup = () => {
    lookupPromise ??= fetchCompatifontCatalog(customBase).catch(
      (error: unknown) => {
        lookupPromise = null;
        throw error;
      },
    );
    return lookupPromise;
  };

  // A fetch ahead passes `stop`, which ends its download at once: the cache then forgets the
  // file, and an open fetches it again with the whole of the network.
  const fetchFile = (
    base: string,
    slug: string,
    filename: string,
    sha256: string,
    stop?: AbortSignal,
  ): Promise<ArrayBuffer[]> => {
    const key = `${slug}/${filename}`;
    const url = resolveCompatifontFileUrl(base, slug, filename);
    return cache.get(key, async () => {
      const bytes = await fetchVerifiedCompatifontBytes(url, sha256, {
        verifySha256: verify,
        ...(stop ? { signal: stop } : {}),
      });
      const copy = new Uint8Array(bytes.byteLength);
      copy.set(bytes);
      return [copy.buffer];
    });
  };

  const source = async (
    needs: readonly FontNeed[],
    onProgress?: (loaded: number, total: number) => void,
  ): Promise<ArrayBuffer[]> => {
    const { base, lookup } = await loadLookup();
    const items = resolveCompatifontFiles(lookup, needs);
    const total = items.length;
    let loaded = 0;
    onProgress?.(0, total);
    const jobs = items.map(async (item) => {
      const buffers = await fetchFile(
        base,
        item.slug,
        item.filename,
        item.sha256,
      );
      loaded += 1;
      onProgress?.(loaded, total);
      return buffers;
    });
    return (await Promise.all(jobs)).flat();
  };
  // The regular faces of the families that most documents take, one at a time, into the same
  // cache.
  const warm = async (stop: AbortSignal): Promise<void> => {
    const { base, lookup } = await loadLookup();
    for (const slug of WARM_FAMILIES) {
      const family = lookup.get(normalizeFamilyKey(slug));
      const file = family && selectCompatifontFaceFile(family, "regular");
      if (stop.aborted) return;
      if (file) await fetchFile(base, slug, file.filename, file.sha256, stop);
    }
  };
  return Object.assign(source, { warm });
}
