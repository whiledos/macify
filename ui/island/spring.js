const TAU = Math.PI * 2;

export const Springs = {
  morph:    { response: 0.52, damping: 0.74 },
  morphH:   { response: 0.58, damping: 0.80 },
  collapse: { response: 0.46, damping: 0.86 },
  snappy:   { response: 0.30, damping: 0.86 },
  bouncy:   { response: 0.42, damping: 0.62 },
  smooth:   { response: 0.40, damping: 1.00 },
  content:  { response: 0.34, damping: 1.00 },
  press:    { response: 0.22, damping: 0.70 },
  bar:      { response: 0.16, damping: 0.58 },
  gentle:   { response: 0.80, damping: 1.00 },
};

export function solve(x, v, target, dt, response, damping) {
  const d = x - target;
  const w0 = TAU / Math.max(response, 1e-4);
  const z = damping;
  if (z < 1) {
    const wd = w0 * Math.sqrt(1 - z * z);
    const e = Math.exp(-z * w0 * dt);
    const A = d;
    const B = (v + z * w0 * d) / wd;
    const c = Math.cos(wd * dt);
    const s = Math.sin(wd * dt);
    const nx = e * (A * c + B * s);
    const nv = e * (-z * w0 * (A * c + B * s) + (-A * wd * s + B * wd * c));
    return [target + nx, nv];
  }
  if (z === 1) {
    const e = Math.exp(-w0 * dt);
    const B = v + w0 * d;
    const nx = e * (d + B * dt);
    const nv = e * (B - w0 * (d + B * dt));
    return [target + nx, nv];
  }
  const q = Math.sqrt(z * z - 1);
  const r1 = -w0 * (z - q);
  const r2 = -w0 * (z + q);
  const c2 = (v - r1 * d) / (r2 - r1);
  const c1 = d - c2;
  const e1 = Math.exp(r1 * dt);
  const e2 = Math.exp(r2 * dt);
  return [target + c1 * e1 + c2 * e2, r1 * c1 * e1 + r2 * c2 * e2];
}

export class Spring {
  constructor(value = 0, params = Springs.morph, precision = 0.01) {
    this.x = value;
    this.v = 0;
    this.target = value;
    this.response = params.response;
    this.damping = params.damping;
    this.precision = precision;
    this.settled = true;
  }

  to(target, params) {
    if (params) {
      this.response = params.response;
      this.damping = params.damping;
    }
    if (target !== this.target) {
      this.target = target;
      this.settled = false;
    }
    return this;
  }

  impulse(velocity) {
    this.v += velocity;
    this.settled = false;
    return this;
  }

  snap(value) {
    this.x = value;
    this.target = value;
    this.v = 0;
    this.settled = true;
    return this;
  }

  step(dt) {
    if (this.settled) return false;
    let remaining = dt;
    while (remaining > 0) {
      const h = Math.min(remaining, 1 / 120);
      [this.x, this.v] = solve(this.x, this.v, this.target, h, this.response, this.damping);
      remaining -= h;
    }
    if (Math.abs(this.x - this.target) < this.precision && Math.abs(this.v) < this.precision * 10) {
      this.x = this.target;
      this.v = 0;
      this.settled = true;
    }
    return true;
  }
}

const easingCache = new Map();

export function springEasing(params = Springs.bouncy, from = 0, initialVelocity = 0) {
  const key = `${params.response}|${params.damping}|${from}|${initialVelocity}`;
  if (easingCache.has(key)) return easingCache.get(key);
  const dt = 1 / 120;
  let x = from;
  let v = initialVelocity;
  const samples = [x];
  let t = 0;
  let still = 0;
  while (t < 4) {
    [x, v] = solve(x, v, 1, dt, params.response, params.damping);
    samples.push(x);
    t += dt;
    still = Math.abs(1 - x) < 0.0008 && Math.abs(v) < 0.01 ? still + 1 : 0;
    if (still > 6) break;
  }
  samples[samples.length - 1] = 1;
  const step = Math.max(1, Math.floor(samples.length / 90));
  const pts = [];
  for (let i = 0; i < samples.length; i += step) pts.push(+samples[i].toFixed(4));
  if (pts[pts.length - 1] !== 1) pts.push(1);
  const result = { easing: `linear(${pts.join(", ")})`, duration: Math.round(t * 1000) };
  easingCache.set(key, result);
  return result;
}

export function animateSpring(el, keyframes, params = Springs.bouncy, extra = {}) {
  const { easing, duration } = springEasing(params);
  return el.animate(keyframes, { duration, easing, fill: "both", ...extra });
}

export const clamp = (v, a = 0, b = 1) => Math.min(b, Math.max(a, v));
export const lerp = (a, b, t) => a + (b - a) * t;
export const smoothstep = (a, b, x) => {
  const t = clamp((x - a) / (b - a));
  return t * t * (3 - 2 * t);
};
export const rubber = (offset, limit) => {
  const sign = Math.sign(offset);
  const d = Math.abs(offset);
  return sign * limit * (1 - 1 / (d / limit * 0.55 + 1));
};
