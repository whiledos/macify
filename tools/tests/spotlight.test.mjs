import test from "node:test";
import assert from "node:assert/strict";
import { evaluate, show } from "../../ui/spotlight/calc.js";

test("arithmetic with precedence, powers and parentheses", () => {
  assert.equal(evaluate("1+2*3"), 7);
  assert.equal(evaluate("(1+2)*3"), 9);
  assert.equal(evaluate("2^3^2"), 512);
  assert.equal(evaluate("-4+10"), 6);
  assert.equal(evaluate("10/4"), 2.5);
  assert.equal(evaluate("2 × 3 ÷ 4"), 1.5);
  assert.equal(evaluate("1,5+1"), 2.5);
});

test("functions, constants and percent", () => {
  assert.equal(evaluate("sqrt(16)+2"), 6);
  assert.ok(Math.abs(evaluate("2*pi") - 6.283185307) < 1e-8);
  assert.equal(evaluate("50%*8"), 4);
  assert.equal(evaluate("10 % 3"), 1);
  assert.equal(evaluate("abs(-3)"), 3);
});

test("anything that is not a calculation gives null", () => {
  assert.equal(evaluate("5"), null, "a bare number is not a calculation");
  assert.equal(evaluate("notepad"), null);
  assert.equal(evaluate(""), null);
  assert.equal(evaluate("1+"), null);
  assert.equal(evaluate("(1+2"), null);
  assert.equal(evaluate("1/0"), null);
  assert.equal(evaluate("2 +* 3"), null);
  assert.equal(evaluate("chrome 2+2"), null);
});

test("results are shown without float noise", () => {
  assert.equal(show(0.1 + 0.2), "0.3");
  assert.equal(show(1 / 3), "0.333333333333");
  assert.equal(show(42), "42");
});
