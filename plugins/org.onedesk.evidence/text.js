// Texts and times as the register's pages show them.

export const str = (v) => (typeof v === "string" ? v : v === null || v === undefined ? "" : String(v));
const pad = (n) => String(n).padStart(2, "0");

/** A text of the plugin's in the page's language, with `{name}` filled. */
export function say(ctx, key, vars) {
  const label = ctx.t(key);
  let text = typeof label === "string" ? label : (label && (label[ctx.locale] || label["en-US"])) || key;
  for (const k of Object.keys(vars || {})) text = text.split(`{${k}}`).join(String(vars[k]));
  return text;
}

/** “1 item”, “3 items”: the text of `key.one` or `key.other` by `count` (one = exactly 1, as in English; languages
 * without plural forms give the same text for both). */
export function counted(ctx, key, count) {
  return say(ctx, `${key}.${count === 1 ? "one" : "other"}`, { count });
}

/** The local day of a time, `YYYY-MM-DD`. */
export function dayOf(ms) {
  const d = new Date(ms);
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

/** `YYYY-MM-DD HH:MM`, local. */
export const whenOf = (ms) => {
  const d = new Date(ms);
  return `${dayOf(ms)} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
};

/** `HH:MM` today, else `YYYY-MM-DD HH:MM`. */
export const shortWhen = (ms, now) => (dayOf(ms) === dayOf(now) ? whenOf(ms).slice(11) : whenOf(ms));

/** The host of an address (`https://a.b/c` → `a.b`). */
export const hostOf = (url) => str(url).replace(/^[a-z]+:\/\//i, "").split(/[/?#]/)[0];
