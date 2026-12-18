/**
 * Zero-dependency ICU MessageFormat parser and formatter supporting plain arguments (`{name}`),
 * formatted numbers (`{count, number}`), plurals with `#` and exact matches (`=0`, `=1`), and
 * selects. Quoting follows ICU's default apostrophe mode: `''` is one literal apostrophe, and an
 * apostrophe opens quoted text only before `{`, `}`, or (inside a plural) `#`, so French and
 * Italian elisions stay natural as typed.
 */

export type MessageNode =
  | string
  | { readonly kind: "arg"; readonly name: string; readonly number: boolean }
  | { readonly kind: "pound" }
  | {
      readonly kind: "plural" | "select";
      readonly name: string;
      readonly options: Readonly<Record<string, readonly MessageNode[]>>;
    };

export type MessageValues = Readonly<Record<string, string | number>>;

type Cursor = { text: string; at: number };

function isSyntax(char: string | undefined, inPlural: boolean): boolean {
  return char === "{" || char === "}" || (inPlural && char === "#");
}

function readQuote(cursor: Cursor, inPlural: boolean): string {
  const next = cursor.text[cursor.at + 1];
  if (next === "'") {
    cursor.at += 2;
    return "'";
  }
  if (!isSyntax(next, inPlural)) {
    cursor.at += 1;
    return "'";
  }
  const end = cursor.text.indexOf("'", cursor.at + 1);
  const close = end === -1 ? cursor.text.length : end;
  const quoted = cursor.text.slice(cursor.at + 1, close);
  cursor.at = Math.min(close + 1, cursor.text.length);
  return quoted;
}

function skipSpace(cursor: Cursor): void {
  while (/\s/.test(cursor.text[cursor.at] ?? "")) {
    cursor.at += 1;
  }
}

function readWord(cursor: Cursor): string {
  skipSpace(cursor);
  const match = /^[^\s,{}]+/.exec(cursor.text.slice(cursor.at));
  if (!match) {
    throw new SyntaxError(`Expected a name at ${String(cursor.at)}`);
  }
  cursor.at += match[0].length;
  skipSpace(cursor);
  return match[0];
}

function expect(cursor: Cursor, char: string): void {
  if (cursor.text[cursor.at] !== char) {
    throw new SyntaxError(
      `Expected "${char}" at ${String(cursor.at)} in "${cursor.text}"`,
    );
  }
  cursor.at += 1;
}

function readOptions(
  cursor: Cursor,
  inPlural: boolean,
): Record<string, readonly MessageNode[]> {
  const options: Record<string, readonly MessageNode[]> = {};
  skipSpace(cursor);
  while (cursor.at < cursor.text.length && cursor.text[cursor.at] !== "}") {
    const key = readWord(cursor);
    expect(cursor, "{");
    options[key] = readNodes(cursor, inPlural);
    expect(cursor, "}");
    skipSpace(cursor);
  }
  if (!("other" in options)) {
    throw new SyntaxError(`A plural or select needs "other": "${cursor.text}"`);
  }
  return options;
}

function readArgument(cursor: Cursor): MessageNode {
  const name = readWord(cursor);
  if (cursor.text[cursor.at] === "}") {
    cursor.at += 1;
    return { kind: "arg", name, number: false };
  }
  expect(cursor, ",");
  const type = readWord(cursor);
  if (type === "number") {
    expect(cursor, "}");
    return { kind: "arg", name, number: true };
  }
  if (type !== "plural" && type !== "select") {
    throw new SyntaxError(`Unknown argument type "${type}"`);
  }
  expect(cursor, ",");
  const options = readOptions(cursor, type === "plural");
  expect(cursor, "}");
  return { kind: type, name, options };
}

function readNodes(cursor: Cursor, inPlural: boolean): MessageNode[] {
  const nodes: MessageNode[] = [];
  let literal = "";
  const flush = () => {
    if (literal) {
      nodes.push(literal);
      literal = "";
    }
  };
  while (cursor.at < cursor.text.length) {
    const char = cursor.text.charAt(cursor.at);
    if (char === "}") {
      break;
    }
    if (char === "'") {
      literal += readQuote(cursor, inPlural);
    } else if (char === "{") {
      flush();
      cursor.at += 1;
      nodes.push(readArgument(cursor));
    } else if (inPlural && char === "#") {
      flush();
      cursor.at += 1;
      nodes.push({ kind: "pound" });
    } else {
      literal += char;
      cursor.at += 1;
    }
  }
  flush();
  return nodes;
}

/** Parses an ICU message into its AST nodes, throwing `SyntaxError` on invalid syntax. */
export function parseMessage(text: string): readonly MessageNode[] {
  const cursor = { text, at: 0 };
  const nodes = readNodes(cursor, false);
  if (cursor.at !== text.length) {
    throw new SyntaxError(`Unmatched "}" at ${String(cursor.at)} in "${text}"`);
  }
  return nodes;
}

/** Returns every unique argument name referenced by `nodes`, in order of first appearance. */
export function messageArguments(nodes: readonly MessageNode[]): string[] {
  const names = new Set<string>();
  const visit = (list: readonly MessageNode[]) => {
    for (const node of list) {
      if (typeof node === "string" || node.kind === "pound") {
        continue;
      }
      names.add(node.name);
      if (node.kind === "plural" || node.kind === "select") {
        Object.values(node.options).forEach(visit);
      }
    }
  };
  visit(nodes);
  return [...names];
}

type Formatters = {
  readonly number: Intl.NumberFormat;
  readonly plural: Intl.PluralRules;
};

function valueOf(values: MessageValues, name: string): string | number {
  const value = values[name];
  if (value === undefined) {
    throw new Error(`The message needs the value "${name}"`);
  }
  return value;
}

function pluralBranch(
  node: { readonly options: Readonly<Record<string, readonly MessageNode[]>> },
  count: number,
  rules: Intl.PluralRules,
): readonly MessageNode[] {
  return (
    node.options[`=${String(count)}`] ??
    node.options[rules.select(count)] ??
    node.options["other"] ??
    []
  );
}

function selectBranch(
  node: { readonly options: Readonly<Record<string, readonly MessageNode[]>> },
  key: string,
): readonly MessageNode[] {
  return node.options[key] ?? node.options["other"] ?? [];
}

function renderNode(
  node: Exclude<MessageNode, string>,
  values: MessageValues,
  formatters: Formatters,
  count: number | null,
): string {
  switch (node.kind) {
    case "pound":
      return count === null ? "#" : formatters.number.format(count);
    case "arg": {
      const value = valueOf(values, node.name);
      return node.number
        ? formatters.number.format(Number(value))
        : String(value);
    }
    case "plural": {
      const n = Number(valueOf(values, node.name));
      const branch = pluralBranch(node, n, formatters.plural);
      return render(branch, values, formatters, n);
    }
    case "select":
      return render(
        selectBranch(node, String(valueOf(values, node.name))),
        values,
        formatters,
        count,
      );
  }
}

function render(
  nodes: readonly MessageNode[],
  values: MessageValues,
  formatters: Formatters,
  count: number | null,
): string {
  return nodes
    .map((node) =>
      typeof node === "string"
        ? node
        : renderNode(node, values, formatters, count),
    )
    .join("");
}

function makeFormatters(locale: string): Formatters {
  try {
    return {
      number: new Intl.NumberFormat(locale),
      plural: new Intl.PluralRules(locale),
    };
  } catch {
    return {
      number: new Intl.NumberFormat("en"),
      plural: new Intl.PluralRules("en"),
    };
  }
}

/** Formats parsed `nodes` with `values` in the language `locale`. */
export function formatNodes(
  nodes: readonly MessageNode[],
  values: MessageValues,
  locale: string,
): string {
  return render(nodes, values, makeFormatters(locale), null);
}

/** Parses and formats a single ICU message string with `values` in `locale`. */
export function formatMessage(
  text: string,
  values: MessageValues = {},
  locale = "en",
): string {
  return formatNodes(parseMessage(text), values, locale);
}

export type Translate<K extends string = string> = (
  key: K,
  values?: MessageValues,
) => string;

/**
 * Creates a cached ICU translator over `messages` for `locale`.
 * When `fallback` is provided, missing keys fall back to `fallback[key]` before throwing.
 */
export function createTranslator<K extends string = string>(
  locale: string,
  messages: Partial<Readonly<Record<K, string>>>,
  fallback?: Readonly<Record<K, string>>,
): Translate<K> {
  const formatters = makeFormatters(locale);
  const parsed = new Map<string, readonly MessageNode[]>();
  return (key, values = {}) => {
    let nodes = parsed.get(key);
    if (!nodes) {
      const text = messages[key] ?? fallback?.[key];
      if (text === undefined) {
        throw new Error(`The catalog of ${locale} has no message "${key}"`);
      }
      nodes = parseMessage(text);
      parsed.set(key, nodes);
    }
    return render(nodes, values, formatters, null);
  };
}
