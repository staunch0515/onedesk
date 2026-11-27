import type { PageDescriptor } from "../protocol";
import type { TabState } from "./store";

/** The shell's own pages name themselves (in the interface language); background refreshes leave them alone. */
export const isSelfNamed = (target: string): boolean => target.startsWith("shell:");

/**
 * What a resolved page tells its tab: name, icon, environment use, whether it is gone. One place for the page, the restore and the
 * language/rename refreshes. The kernel titles a plugin's page with its name in the language asked for.
 */
export function tabFieldsFromPage(d: PageDescriptor): Pick<TabState, "icon" | "usesEnv" | "missing" | "title"> {
  return { title: d.title, icon: d.icon, usesEnv: d.usesEnv, missing: !d.found };
}
