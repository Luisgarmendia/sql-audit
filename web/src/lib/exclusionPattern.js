// Pattern for a rule that matches exactly `value`: the agent's glob treats
// `*` and `?` as wildcards, and writes the literal characters `*`, `?` and `[`
// as `[*]`, `[?]` and `[[]`. Backslash is never special.
export function exactPattern(value) {
  return String(value).replace(/[*?[]/g, (c) => "[" + c + "]");
}
