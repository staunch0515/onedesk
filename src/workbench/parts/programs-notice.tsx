import { Badge, Banner, Pane, Text } from "../../design";
import { useI18n } from "../i18n";

/**
 * The programs a plugin asks to run (`PluginPermission.detail` of `programs`: comma separated; bundled ones marked
 * `(plugin)`; stage 1 (D-6): each folder it also looks in for a system program as `<name> in <folder>`).
 */
export function parsePrograms(detail: string | undefined): Array<{ name: string; bundled: boolean; folders: string[] }> {
  const out: Array<{ name: string; bundled: boolean; folders: string[] }> = [];
  const parts = (detail ?? "").split(",").map((s) => s.trim()).filter((s) => s.length > 0);
  for (const s of parts) {
    const inAt = s.indexOf(" in ");
    if (inAt > 0) continue;
    out.push(s.endsWith("(plugin)") ? { name: s.slice(0, -"(plugin)".length).trim(), bundled: true, folders: [] } : { name: s, bundled: false, folders: [] });
  }
  for (const s of parts) {
    const inAt = s.indexOf(" in ");
    if (inAt <= 0) continue;
    const name = s.slice(0, inAt);
    const folder = s.slice(inAt + " in ".length);
    const p = out.find((x) => x.name === name && !x.bundled);
    if (p) p.folders.push(folder);
    else out.push({ name, bundled: false, folders: [folder] });
  }
  return out;
}

/**
 * The separate paragraph for the `programs` permission (D331): programs run with everything the user can reach on this
 * computer, outside the sandbox, so they get a warning of their own (stage 1, D-6: in the danger tone, and every new
 * version needs confirming) and are listed by name with the folders searched for them (D332).
 */
export function ProgramsNotice({ detail }: { detail: string | undefined }) {
  const { t } = useI18n();
  const programs = parsePrograms(detail);
  return (
    <Banner tone="danger" title={t("programs.warning")}>
      <Pane gap="xs">
        <Text size="sm">{t("programs.warningBody")}</Text>
        <Pane direction="row" gap="xs" wrap align="center">
          {programs.map((x) => (
            <Pane key={x.name} direction="row" gap="xs" align="center">
              <Text size="sm" mono>{x.name}</Text>
              {x.bundled && <Badge>{t("programs.bundled")}</Badge>}
            </Pane>
          ))}
        </Pane>
        {programs.filter((x) => x.folders.length > 0).map((x) => (
          <Text key={`${x.name}-in`} size="xs" tone="muted">{t("programs.searchPaths", { name: x.name, folders: x.folders.join(", ") })}</Text>
        ))}
      </Pane>
    </Banner>
  );
}
