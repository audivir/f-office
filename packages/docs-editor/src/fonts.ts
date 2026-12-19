/**
 * The editor's fonts. The editor holds no font: the page gives it the files of the fonts that it
 * starts with, and the files of the families that it asks for while it runs. A font source gives
 * the files of families by Word's names, each family once: the open Compatifont fonts that stand
 * in for them (each file checked against its SHA-256), the page's own fetcher, or none.
 */

import type { FontFetcher } from "@f-office/core";
import {
  fetchCompatifontCatalog,
  fetchVerifiedCompatifontBytes,
  normalizeFamilyKey,
  resolveCompatifontFamily,
  resolveCompatifontFileUrl,
  type CompatifontFamily,
} from "@f-office/core/compatifont";

/** The family in which the editor draws its controls when the page names none: a sans-serif face
 * of the open fonts, as the page has no system font to give the editor. */
export const DEFAULT_UI_FONT = "Arimo CF";

/** The families whose files the editor starts with besides the document's: those that most
 * documents and a new document take (Times New Roman, Calibri, Arial and Aptos, by Word's
 * names), which the open fonts' Tinos CF, Celeborn CF, Arimo CF and Intos CF stand in for. */
export const START_FAMILIES: readonly string[] = ["Times New Roman", "Calibri", "Arial", "Aptos"];

/** A source of the editor's font files. */
export interface EditorFontSource {
  /** The files of the families `families`, by Word's names, that it did not give before: each
   * family once. A family that it has no file for gives none. */
  files(families: readonly string[]): Promise<Uint8Array[]>;
}

/** The source that gives no file. */
export const NO_FONTS: EditorFontSource = {
  files: () => Promise.resolve([]),
};

/** The options of {@link compatifontSource}. */
export interface CompatifontSourceOptions {
  /** The base address of the Compatifont server or mirror; the default server without it. */
  readonly baseUrl?: string;
  /** The `fetch` to use, `globalThis.fetch` without it. */
  readonly fetch?: typeof globalThis.fetch;
  /** Whether to check each file against its SHA-256; where Web Crypto can, without it. */
  readonly verifySha256?: boolean;
}

/** The open Compatifont fonts that stand in for the families: the catalog of the server, read
 * once (again after a failed read), and every file of each family that stands in for one of the
 * names, each family once. */
export function compatifontSource(options: CompatifontSourceOptions = {}): EditorFontSource {
  let catalog: ReturnType<typeof fetchCompatifontCatalog> | null = null;
  const given = new Set<string>();
  const load = () =>
    (catalog ??= fetchCompatifontCatalog(options.baseUrl, {
      ...(options.fetch ? { fetch: options.fetch } : {}),
    }).catch((error: unknown) => {
      catalog = null;
      throw error;
    }));
  return {
    async files(families) {
      const { base, lookup } = await load();
      const chosen: CompatifontFamily[] = [];
      for (const name of families) {
        const family = resolveCompatifontFamily(lookup, { family: name, tried: [] });
        if (family !== undefined && !given.has(family.slug)) {
          given.add(family.slug);
          chosen.push(family);
        }
      }
      const fetchOptions = {
        ...(options.fetch ? { fetch: options.fetch } : {}),
        ...(options.verifySha256 !== undefined ? { verifySha256: options.verifySha256 } : {}),
      };
      try {
        return await Promise.all(
          chosen.flatMap((family) =>
            family.files.map((file) =>
              fetchVerifiedCompatifontBytes(
                resolveCompatifontFileUrl(base, family.slug, file.filename),
                file.sha256,
                fetchOptions,
              ),
            ),
          ),
        );
      } catch (error) {
        // A family whose files did not all load is asked for again next time.
        for (const family of chosen) given.delete(family.slug);
        throw error;
      }
    },
  };
}

/** The page's own fetcher as a source: each family name once, by its normalized name. */
export function fetcherSource(fetcher: FontFetcher): EditorFontSource {
  const asked = new Set<string>();
  return {
    async files(families) {
      const fresh: string[] = [];
      for (const name of families) {
        const key = normalizeFamilyKey(name);
        if (key.length > 0 && !asked.has(key)) {
          asked.add(key);
          fresh.push(name.trim());
        }
      }
      try {
        const results = await Promise.all(fresh.map((name) => fetcher(name)));
        return results.flatMap((result) =>
          result === null || result === undefined ? [] : result instanceof Uint8Array ? [result] : result,
        );
      } catch (error) {
        for (const name of fresh) asked.delete(normalizeFamilyKey(name));
        throw error;
      }
    },
  };
}

/** The font options of the editor. */
export interface FontChoice {
  readonly fonts?: "auto" | "none";
  readonly fontCdnUrl?: string;
  readonly fontFetcher?: FontFetcher;
}

/**
 * The source that the options choose: none for `fonts: "none"`, the page's fetcher, or the
 * Compatifont server at `fontCdnUrl` (the default server without it).
 *
 * @throws TypeError when the options name two sources, such as `fontCdnUrl` and `fontFetcher`,
 * or `fonts: "none"` with either.
 */
export function fontSourceOf(choice: FontChoice, fetchFn?: typeof globalThis.fetch): EditorFontSource {
  const fonts = choice.fonts ?? "auto";
  if (fonts !== "auto" && fonts !== "none") {
    throw new TypeError(`the editor's fonts are "auto" or "none", not ${String(fonts)}`);
  }
  if (choice.fontCdnUrl !== undefined && choice.fontFetcher !== undefined) {
    throw new TypeError("the editor takes fontCdnUrl or fontFetcher, not both");
  }
  if (fonts === "none") {
    if (choice.fontCdnUrl !== undefined || choice.fontFetcher !== undefined) {
      throw new TypeError('the editor\'s fonts "none" take no fontCdnUrl or fontFetcher');
    }
    return NO_FONTS;
  }
  if (choice.fontFetcher !== undefined) {
    return fetcherSource(choice.fontFetcher);
  }
  return compatifontSource({
    ...(choice.fontCdnUrl !== undefined ? { baseUrl: choice.fontCdnUrl } : {}),
    ...(fetchFn ? { fetch: fetchFn } : {}),
  });
}

/** The families that the editor starts with: the controls' family, {@link START_FAMILIES} and the
 * families that the document asks for, each once, in that order. */
export function startFamilies(uiFont: string, documentFamilies: readonly string[]): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const name of [uiFont, ...START_FAMILIES, ...documentFamilies]) {
    const key = normalizeFamilyKey(name);
    if (key.length > 0 && !seen.has(key)) {
      seen.add(key);
      out.push(name.trim());
    }
  }
  return out;
}
