import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import { ru } from "../../ui/kit/lang-ru.js";
import { uk } from "../../ui/kit/lang-uk.js";
import { pick, setLanguage, t } from "../../ui/kit/i18n.js";

const panels = JSON.parse(fs.readFileSync(new URL("../../ui/settings/panels.json", import.meta.url), "utf8")).panels;
const strings = new Set();
for (const panel of panels) {
  strings.add(panel.title);
  for (const group of panel.groups || []) {
    if (group.title) strings.add(group.title);
    for (const row of group.rows) {
      strings.add(row.label);
      for (const text of [row.help, row.confirm, ...(row.ends || []), ...(row.options || []).map((o) => o[1])]) if (text) strings.add(text);
    }
  }
}
// the same in every language: shortcuts, product names, a dash, the language names themselves
const SAME = /^(—|Alt|Ctrl|Shift|Alt\+Space|Ctrl\+Space|Ctrl\+Alt\+Space|English|Русский|Українська)$/;

for (const [name, table] of [["Russian", ru], ["Ukrainian", uk]]) {
  test(`${name} translates every string of the Settings window`, () => {
    const missing = [...strings].filter((s) => !SAME.test(s) && !(s in table));
    assert.deepEqual(missing, []);
  });
}

test("the two tables have the same keys", () => {
  assert.deepEqual(Object.keys(ru).sort(), Object.keys(uk).sort());
});

test("the language follows the setting, or Windows when automatic", () => {
  assert.equal(pick("ru"), "ru");
  assert.equal(pick("auto", "uk-UA"), "uk");
  assert.equal(pick("auto", "de-DE"), "en");
  assert.equal(pick("en", "ru-RU"), "en");
});

test("t() translates when a language is set and falls back to English", () => {
  globalThis.document = { documentElement: {} };
  setLanguage("ru");
  assert.equal(t("Open at login"), "Открывать при входе");
  assert.equal(t("No such text"), "No such text");
  setLanguage("en");
  assert.equal(t("Open at login"), "Open at login");
});
