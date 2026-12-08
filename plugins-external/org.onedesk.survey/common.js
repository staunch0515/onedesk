// Shared by the survey's roles (stage 6.5 §10, D715): words, the question types, and an answer as the public
// specification writes it (§30: the question as it was, and what was answered — readable without this plugin).

export const PLUGIN = "org.onedesk.survey";
export const full = (k) => `${PLUGIN}:${k}`;
export const short = (kind) => String(kind || "").split(":").pop();
export const NONE = { type: "none" };
export const str = (v) => (typeof v === "string" ? v : v === null || v === undefined ? "" : String(v));
export const rows = (v) => (Array.isArray(v) ? v.filter((r) => r && typeof r === "object") : []);

/** A plugin text as a string in the context's language, `{name}` filled from `vars`. */
export function say(ctx, key, vars) {
  const label = ctx.t(key);
  let text = typeof label === "string" ? label : (label && (label[ctx.locale] || label["en-US"])) || key;
  for (const k of Object.keys(vars || {})) text = text.split(`{${k}}`).join(String(vars[k]));
  return text;
}

/** The body as the person sees it now: what is typed and not saved over what is saved. */
export function bodyNow(ctx) {
  const b = Object.assign({}, (ctx.resource && ctx.resource.body) || {});
  if (ctx.draft) for (const [k, v] of Object.entries(ctx.draft)) if (k.startsWith("body.")) b[k.slice(5)] = v;
  return b;
}

/** A day as `YYYY-MM-DD` (local). */
export function day(ms) {
  const d = new Date(Number(ms) || 0);
  const p = (n) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`;
}

/**
 * Question types (§10.1): one choice, several choices, a score (1–5 or 1–10), a short text, a long text, and the
 * comment table (where, the text there, the comment, the reason; as many rows as one likes).
 */
export const TYPES = ["single", "multi", "score", "short", "long", "comments"];
export const COMMENT_COLUMNS = ["where", "text", "comment", "reason"];
const MAX_Q = 200;
const MAX_OPTIONS = 50;

/** Options written one per line or separated by commas (Chinese or Western). */
export function optionsOf(text) {
  return str(text)
    .split(/[\n,，、]/)
    .map((s) => s.trim())
    .filter(Boolean)
    .slice(0, MAX_OPTIONS);
}

/** The questions of a form, made safe: `[{ q, type, options, scale, required }]`. */
export function questionsOf(body) {
  return rows(body && body.questions)
    .map((r) => {
      const type = TYPES.includes(r.type) ? r.type : "short";
      const out = { q: str(r.q).trim(), type, required: r.required === true };
      if (type === "single" || type === "multi") out.options = optionsOf(r.options);
      if (type === "score") out.scale = Number(r.options) === 10 || str(r.options).trim() === "10" ? 10 : 5;
      return out;
    })
    .filter((x) => x.q)
    .slice(0, MAX_Q);
}

/** Whether an answer is empty (a required question cannot be handed in so). */
export function emptyAnswer(a) {
  if (!a) return true;
  if (a.type === "multi") return !Array.isArray(a.value) || a.value.length === 0;
  if (a.type === "comments") return rows(a.rows).length === 0;
  return str(a.value).trim() === "";
}

/**
 * The answers as §30 writes them, from a response's typed values (`a.<i>`): each with its question as it was.
 * A choice is kept as the option's text (not its place), so it reads the same if the options are reordered later.
 */
export function answersOf(questions, values) {
  return questions.map((q, i) => {
    const v = values ? values[`a.${i}`] : undefined;
    const base = { q: q.q, type: q.type };
    if (q.type === "single") return { ...base, options: q.options, value: q.options[Number(v)] !== undefined && str(v) !== "" ? q.options[Number(v)] : "" };
    if (q.type === "multi") {
      const picked = str(v).split(",").filter((x) => x !== "" && q.options[Number(x)] !== undefined).map((x) => q.options[Number(x)]);
      return { ...base, options: q.options, value: picked };
    }
    if (q.type === "score") return { ...base, scale: q.scale, value: Number(v) >= 1 && Number(v) <= q.scale ? Number(v) : "" };
    if (q.type === "comments")
      return { ...base, rows: rows(v).map((r) => Object.fromEntries(COMMENT_COLUMNS.map((k) => [k, str(r[k]).slice(0, 4000)]))).filter((r) => COMMENT_COLUMNS.some((k) => r[k].trim())).slice(0, 500) };
    return { ...base, value: str(v).slice(0, q.type === "long" ? 20000 : 1000) };
  });
}

/** One answer as words (for the readable form and the tables). */
export function answerText(a) {
  if (!a) return "";
  if (a.type === "multi") return (Array.isArray(a.value) ? a.value : []).map(str).join("、");
  if (a.type === "comments") return rows(a.rows).map((r) => `${str(r.where)}：${str(r.comment)}`).join("；");
  return str(a.value);
}

/** Answers in §30's form, made safe when read back (another plugin's or an older version's). */
export function readAnswers(v) {
  return rows(v).map((a) => ({
    q: str(a.q),
    type: TYPES.includes(a.type) ? a.type : "short",
    ...(Array.isArray(a.options) ? { options: a.options.map(str) } : {}),
    ...(a.scale ? { scale: Number(a.scale) } : {}),
    ...(a.type === "comments" ? { rows: rows(a.rows) } : { value: Array.isArray(a.value) ? a.value.map(str) : typeof a.value === "number" ? a.value : str(a.value) }),
  }));
}

/** The readable form of answers (Markdown; 原-33): the question, then what was answered. */
export function answersMarkdown(answers) {
  const out = [];
  for (const a of readAnswers(answers)) {
    out.push(`**${a.q}**`);
    if (a.type === "comments") {
      for (const r of rows(a.rows)) out.push(`- ${str(r.where)}｜${str(r.text)}｜${str(r.comment)}｜${str(r.reason)}`);
      if (rows(a.rows).length === 0) out.push("—");
    } else out.push(answerText(a) || "—");
  }
  return out.join("\n\n");
}

/** Who answered, in words: a name, or "anonymous" with its ballot's first four. */
export function whoText(ctx, from) {
  if (!from) return say(ctx, "who.nobody");
  if (from.anonymous) return from.ballot ? say(ctx, "who.anonymousBallot", { ballot: str(from.ballot) }) : say(ctx, "who.anonymous");
  return str(from.name) || str(from.fingerprint).slice(0, 12);
}
