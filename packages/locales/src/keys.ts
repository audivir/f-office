/**
 * Placeholder types during source-only typechecking; `scripts/build.mjs` overwrites
 * `dist/keys.d.ts` with the exact generated literal union from `../../locales/en.json`.
 */
export type MessageKey = string;

export type Messages = Readonly<Record<MessageKey, string>>;

export type PartialMessages = Partial<Messages>;
