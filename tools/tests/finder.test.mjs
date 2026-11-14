// Tests of the Finder page's pure modules.   node --test tools/tests
import test from "node:test";
import assert from "node:assert/strict";
import { fmtSize, fmtDate, shownName, stemLength, baseName, joinPath, samePath, plural } from "../../ui/finder/format.js";
import { History } from "../../ui/finder/history.js";

test("sizes use decimal units and carry over like the Rust side", () => {
  assert.equal(fmtSize(0), "0 bytes");
  assert.equal(fmtSize(1), "1 byte");
  assert.equal(fmtSize(532), "532 bytes");
  assert.equal(fmtSize(1000), "1 KB");
  assert.equal(fmtSize(1500), "2 KB");
  assert.equal(fmtSize(999_999), "1 MB");
  assert.equal(fmtSize(1_234_567), "1.2 MB");
  assert.equal(fmtSize(12_000_000), "12 MB");
  assert.equal(fmtSize(3_400_000_000), "3.4 GB");
});

test("dates say today and yesterday", () => {
  const noon = new Date(2025, 10, 14, 12, 0).getTime() / 1000;
  const at = (days, hour = 9) => new Date(2025, 10, 14 - days, hour, 5).getTime() / 1000;
  assert.match(fmtDate(at(0), noon, "en-GB"), /^Today at /);
  assert.match(fmtDate(at(1), noon, "en-GB"), /^Yesterday at /);
  assert.match(fmtDate(at(40), noon, "en-GB"), /^5 Oct 2025 at /);
  assert.equal(fmtDate(0, noon), "—");
});

test("extensions are hidden only when asked, and the rename field selects the stem", () => {
  const file = { name: "Report.TXT", ext: "txt", isDir: false };
  assert.equal(shownName(file, true), "Report.TXT");
  assert.equal(shownName(file, false), "Report");
  assert.equal(shownName({ name: "Photos", ext: "", isDir: true }, false), "Photos");
  assert.equal(shownName({ name: "v1.2", ext: "2", isDir: true }, false), "v1.2");
  assert.equal(stemLength("Report.txt", false), 6);
  assert.equal(stemLength("archive.tar.gz", false), 11);
  assert.equal(stemLength(".gitignore", false), 10);
  assert.equal(stemLength("v1.2", true), 4);
});

test("path helpers", () => {
  assert.equal(baseName("C:\\Users\\me\\a.txt"), "a.txt");
  assert.equal(baseName("C:\\Users\\me\\"), "me");
  assert.equal(joinPath("C:\\", "x"), "C:\\x");
  assert.equal(joinPath("C:\\Users", "x"), "C:\\Users\\x");
  assert.ok(samePath("C:\\Users\\Me\\", "c:\\users\\me"));
  assert.equal(plural(1, "item"), "1 item");
  assert.equal(plural(3, "item"), "3 items");
});

test("history goes back and forward and drops the forward part on a new visit", () => {
  const h = new History("C:\\a");
  assert.ok(!h.canBack && !h.canForward);
  assert.ok(h.visit("C:\\b"));
  assert.ok(h.visit("C:\\c"));
  assert.ok(!h.visit("c:\\C\\"), "the same place is not a visit");
  assert.equal(h.back(), "C:\\b");
  assert.equal(h.back(), "C:\\a");
  assert.equal(h.back(), null);
  assert.equal(h.forward(), "C:\\b");
  assert.ok(h.visit("C:\\d"));
  assert.ok(!h.canForward, "going somewhere new forgets the way forward");
  assert.equal(h.back(), "C:\\b");
});

test("history has a limit and can forget a deleted folder", () => {
  const h = new History("0", 3);
  ["1", "2", "3"].forEach((p) => h.visit(p));
  assert.deepEqual(h.stack, ["1", "2", "3"]);
  assert.equal(h.current, "3");

  const g = new History("C:\\a");
  g.visit("C:\\gone");
  g.visit("C:\\b");
  g.forget("C:\\gone");
  assert.deepEqual(g.stack, ["C:\\a", "C:\\b"]);
  assert.equal(g.current, "C:\\b");
  assert.equal(g.back(), "C:\\a");
});
