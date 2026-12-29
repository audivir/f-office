/** The targets whose pages the viewer can draw, the first by default. */
export const TARGETS = [
  { id: "word-win", label: "Word for Windows" },
  { id: "word-web", label: "Word for the web" },
  { id: "word-mac", label: "Word for Mac" },
] as const;

/** The target of the page's URL, or the first target. */
export function urlTarget(search: string): string {
  const id = new URLSearchParams(search).get("target");
  return TARGETS.find((target) => target.id === id)?.id ?? TARGETS[0].id;
}

/** Writes `value` under `name` into the page's URL, which keeps the rest of it. */
export function setUrlValue(name: string, value: string): void {
  const params = new URLSearchParams(window.location.search);
  params.set(name, value);
  window.history.replaceState(null, "", `?${params.toString()}`);
}

/** Writes the target into the page's URL, which keeps the rest of it. */
export function setUrlTarget(id: string): void {
  setUrlValue("target", id);
}

/** The first DOCX file among dropped or picked files. */
export function docxFile(files: Iterable<File> | null): File | undefined {
  return [...(files ?? [])].find((file) =>
    file.name.toLowerCase().endsWith(".docx"),
  );
}
