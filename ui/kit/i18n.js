// Interface language. The English text is the key: `t("Open at login")` returns it unchanged
// for English and its translation for Russian or Ukrainian. Text without a translation stays English.
import { ru } from "./lang-ru.js";
import { uk } from "./lang-uk.js";

const tables = { ru, uk };
let table = null;

// "auto" follows the browser's (that is, Windows') language.
export function pick(setting, navigatorLanguage = (typeof navigator !== "undefined" ? navigator.language : "en")) {
  const code = setting === "auto" || !setting ? String(navigatorLanguage).slice(0, 2).toLowerCase() : setting;
  return code in tables ? code : "en";
}

export function setLanguage(setting) {
  table = tables[pick(setting)] ?? null;
  document.documentElement.lang = table ? pick(setting) : "en";
}

export const t = (text) => (table && text in table ? table[text] : text);
export const languages = tables;
