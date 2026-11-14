// The calculator row of Spotlight: evaluates "12*(3+4)", "sqrt(16)+2^3", "15% * 80". Pure; tested by
// tools/tests/spotlight.test.mjs. Returns null when the text is not arithmetic.

const FUNCTIONS = {
  sqrt: Math.sqrt, abs: Math.abs, sin: Math.sin, cos: Math.cos, tan: Math.tan, ln: Math.log, log: Math.log10,
  exp: Math.exp, round: Math.round, floor: Math.floor, ceil: Math.ceil,
};
const CONSTANTS = { pi: Math.PI, e: Math.E };

function tokenize(text) {
  const tokens = [];
  const re = /\s*(?:(\d+(?:[.,]\d+)?|[.,]\d+)|([a-z]+)|([-+*/^%()×÷]))/gy;
  let at = 0, m;
  while (at < text.length && (re.lastIndex = at, m = re.exec(text))) {
    if (m[1] !== undefined) tokens.push({ n: parseFloat(m[1].replace(",", ".")) });
    else if (m[2] !== undefined) tokens.push({ w: m[2] });
    else tokens.push({ o: m[3] === "×" ? "*" : m[3] === "÷" ? "/" : m[3] });
    at = re.lastIndex;
  }
  return /^\s*$/.test(text.slice(at)) ? tokens : null;
}

export function evaluate(text) {
  const tokens = tokenize(text.trim().toLowerCase());
  if (!tokens || !tokens.length) return null;
  // a bare number or word is not a calculation
  if (!tokens.some((t) => t.o && t.o !== "(" && t.o !== ")") && !tokens.some((t) => t.w in FUNCTIONS)) return null;
  let i = 0;
  const peek = () => tokens[i];
  const op = (o) => peek()?.o === o && (i++, true);
  const fail = () => { throw new SyntaxError("bad expression"); };

  function expr() {
    let v = term();
    for (;;) { if (op("+")) v += term(); else if (op("-")) v -= term(); else return v; }
  }
  function term() {
    let v = power();
    for (;;) {
      if (op("*")) v *= power();
      else if (op("/")) v /= power();
      else if (peek()?.o === "%" && tokens[i + 1] && (tokens[i + 1].n !== undefined || tokens[i + 1].w || tokens[i + 1].o === "(")) { i++; v %= power(); }
      else return v;
    }
  }
  function power() {
    const base = unary();
    return op("^") ? Math.pow(base, power()) : base;
  }
  function unary() {
    if (op("-")) return -unary();
    if (op("+")) return unary();
    return postfix();
  }
  function postfix() {
    let v = atom();
    // 15% means 15/100 unless a value follows (then it is the modulo operator, handled in term)
    while (peek()?.o === "%" && !(tokens[i + 1] && (tokens[i + 1].n !== undefined || tokens[i + 1].w || tokens[i + 1].o === "("))) { i++; v /= 100; }
    return v;
  }
  function atom() {
    const t = tokens[i++];
    if (!t) fail();
    if (t.n !== undefined) return t.n;
    if (t.o === "(") { const v = expr(); if (!op(")")) fail(); return v; }
    if (t.w) {
      if (t.w in CONSTANTS) return CONSTANTS[t.w];
      if (t.w in FUNCTIONS) { if (!op("(")) fail(); const v = expr(); if (!op(")")) fail(); return FUNCTIONS[t.w](v); }
    }
    return fail();
  }

  try {
    const v = expr();
    if (i !== tokens.length || !Number.isFinite(v)) return null;
    return v;
  } catch (_) { return null; }
}

// 0.1+0.2 shows as 0.3, 1/3 as 0.333333333333
export function show(value) {
  return String(Number(value.toPrecision(12)));
}
