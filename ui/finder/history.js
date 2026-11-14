// Back / forward navigation of one tab. Pure; tested by tools/tests/finder.test.mjs.

const same = (a, b) => a.replace(/[\\/]+$/, "").toLowerCase() === b.replace(/[\\/]+$/, "").toLowerCase();

export class History {
  constructor(start, limit = 100) {
    this.stack = [start];
    this.at = 0;
    this.limit = limit;
  }

  get current() { return this.stack[this.at]; }
  get canBack() { return this.at > 0; }
  get canForward() { return this.at < this.stack.length - 1; }

  // Go somewhere new: forward history is dropped. Returns false when it is where we already are.
  visit(path) {
    if (same(path, this.current)) return false;
    this.stack.splice(this.at + 1);
    this.stack.push(path);
    if (this.stack.length > this.limit) this.stack.shift();
    this.at = this.stack.length - 1;
    return true;
  }

  back() { return this.canBack ? this.stack[--this.at] : null; }
  forward() { return this.canForward ? this.stack[++this.at] : null; }

  // A folder that no longer exists is removed from the way back.
  forget(path) {
    const keep = [];
    let at = 0;
    this.stack.forEach((p, i) => {
      if (same(p, path) && i !== this.at) return;
      if (i <= this.at) at = keep.length;
      keep.push(p);
    });
    this.stack = keep;
    this.at = at;
  }
}
