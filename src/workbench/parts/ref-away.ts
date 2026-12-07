import type { useI18n } from "../i18n";
import type { RefInfo } from "../protocol";

/** D826: a broken reference that came in a package says what it points to and where that is; otherwise the plain hint. */
export function awayText(t: ReturnType<typeof useI18n>["t"], info: RefInfo): string {
  const away = info.away;
  if (!away) return t("refs.missingHint", { text: info.text });
  if (!away.title) return t("refs.awayName", { name: away.name });
  const book = away.publisherName ? t("refs.awayBookBy", { title: away.title, publisher: away.publisherName }) : t("refs.awayBook", { title: away.title });
  return t(away.edition != null ? "refs.awayEdition" : "refs.awayIn", { name: away.name, book, edition: away.edition ?? 0 });
}
