// GERADO por `rors contracts` (Rust on Rails) a partir de config/locales/*/*.ftl: não edite.
// Mude os `.ftl` e gere de novo. `t("chave", { arg })` formata como o `t!` do servidor.

export const locales = ["en", "pt-BR"] as const;
export type Locale = (typeof locales)[number];
export const defaultLocale: Locale = "pt-BR";

/** Os argumentos de cada mensagem. */
export type Messages = {
  "home-running": { readonly "env": Value };
};
export type MessageKey = keyof Messages;

export type Value = string | number;
type Args = Readonly<Record<string, Value | undefined>>;
type Formatter = (a: Args, d: number) => string;
type Catalog = Record<string, Formatter>;

// Controles bidirecionais explícitos: removidos dos argumentos de texto, como no servidor.
const BIDI = /[\u202A-\u202E\u2066-\u2069\u200E\u200F\u061C]/g;

function v(a: Args, name: string): string {
  const x = a[name];
  if (x === undefined) return "{$" + name + "}";
  return typeof x === "number" ? String(x) : x.replace(BIDI, "");
}

function num(x: Value | undefined, minFraction: number | undefined): string {
  const n = typeof x === "string" ? Number(x) : x;
  if (n === undefined || !Number.isFinite(n)) return "{NUMBER()}";
  let text = String(n);
  if (minFraction !== undefined) {
    const dot = text.indexOf(".");
    const have = dot < 0 ? 0 : text.length - dot - 1;
    if (have < minFraction) text += (dot < 0 ? "." : "") + "0".repeat(minFraction - have);
  }
  return text;
}

function r(catalog: Catalog, key: string, a: Args, d: number, missing: string): string {
  const f = catalog[key];
  return f && d < MAX_DEPTH ? f(a, d + 1) : missing;
}

const MAX_DEPTH = 16;

const plurals = new Map<string, Intl.PluralRules>();
const CATEGORIES = new Set(["zero", "one", "two", "few", "many", "other"]);

function category(loc: string, type: Intl.PluralRuleType, n: number): string {
  const id = loc + "/" + type;
  let rules = plurals.get(id);
  if (!rules) {
    rules = new Intl.PluralRules(loc, { type });
    plurals.set(id, rules);
  }
  return rules.select(n);
}

// A primeira variante que combina, na ordem do `.ftl`; senão, a padrão (`*[…]`).
function sel(
  loc: string,
  value: Value | undefined,
  type: Intl.PluralRuleType,
  exact: boolean,
  keys: readonly Value[],
  variants: readonly (() => string)[],
  fallback: number,
): string {
  let index = fallback;
  if (value !== undefined) {
    const found = keys.findIndex((k) =>
      typeof value === "number"
        ? typeof k === "number"
          ? exact && k === value
          : CATEGORIES.has(k) && category(loc, type, value) === k
        : typeof k === "string" && k === value,
    );
    if (found >= 0) index = found;
  }
  const f = variants[index];
  return f ? f() : "";
}

// Usadas ou não pelas mensagens deste projeto (`noUnusedLocals`).
void [v, num, r, sel];

function catalog0(): Catalog {
  const loc = "en";
  const m: Catalog = {};
  const tm: Catalog = {};
  m["home-running"] = (_a, _d) => "Rust on Rails is running in the " + v(_a, "env") + " environment.";
  void loc;
  void tm;
  return m;
}

function catalog1(): Catalog {
  const loc = "pt-BR";
  const m: Catalog = {};
  const tm: Catalog = {};
  m["home-running"] = (_a, _d) => "Rust on Rails está funcionando no ambiente " + v(_a, "env") + ".";
  void loc;
  void tm;
  return m;
}

const catalogs: Record<Locale, Catalog> = {
  "en": catalog0(),
  "pt-BR": catalog1(),
};

function find(tag: string): Locale | undefined {
  const wanted = tag.trim().toLowerCase();
  const exact = locales.find((l) => l.toLowerCase() === wanted);
  if (exact) return exact;
  const language = wanted.split("-")[0];
  return locales.find((l) => l.toLowerCase().split("-")[0] === language);
}

/** O idioma disponível para as preferências dadas (`navigator.languages`), ou o padrão. */
export function negotiate(preferred: readonly string[]): Locale {
  for (const tag of preferred) {
    const found = find(tag);
    if (found) return found;
  }
  return defaultLocale;
}

let current: Locale = typeof navigator === "undefined" ? defaultLocale : negotiate(navigator.languages ?? []);

/** Troca o idioma de `t` (`"en"`, `"pt-br"`; sem correspondência, o padrão). */
export function setLocale(tag: string): Locale {
  current = find(tag) ?? defaultLocale;
  return current;
}

/** O idioma em uso por `t`. */
export function getLocale(): Locale {
  return current;
}

/**
 * A mensagem `key` no idioma em uso, com os argumentos que ela pede. Sem a mensagem no idioma,
 * usa o padrão, como o servidor.
 */
export function t<K extends MessageKey>(
  key: K,
  ...args: Messages[K] extends Record<string, never> ? [] : [Messages[K]]
): string {
  const a: Args = args[0] ?? {};
  const f = catalogs[current][key] ?? catalogs[defaultLocale][key];
  return f ? f(a, 0) : key;
}
