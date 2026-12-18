# @f-office/locales

Shared BCP-47 locale metadata, a zero-dependency ICU MessageFormat translator, generated TypeScript message-key types, and lazy per-language catalogs for F-Office (`@f-office/docs`, `@f-office/docs-react`, `@f-office/app`, and the F-Office editor).

All catalogs are built directly from the single source of truth in the repository root `locales/*.json` directory.

## Usage

```ts
import { createTranslator, matchLanguage } from "@f-office/locales";

const locale = matchLanguage(navigator.language) ?? "en";
const { default: messages } = await import(`@f-office/locales/${locale}`);
const t = createTranslator(locale, messages);

t("common.pageOfTotal", { current: 1, total: 12 });
```
