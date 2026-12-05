import type { EventMessage } from "../generated";
import { toKernelError } from "../errors";
import type { Transport } from "./transport";

export function isTauri(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

/** Desktop window: Tauri command `protocol_request` and event `protocol-event` (week1-protocol §2). */
export async function createTauriTransport(): Promise<Transport> {
  const { invoke } = await import("@tauri-apps/api/core");
  const { listen } = await import("@tauri-apps/api/event");
  const handlers = new Set<(event: EventMessage) => void>();
  const unlisten = await listen<EventMessage>("protocol-event", (e) => handlers.forEach((h) => h(e.payload)));
  return {
    async request(method, params) {
      try {
        return await invoke("protocol_request", { method, params: params ?? null });
      } catch (error) {
        throw toKernelError(error);
      }
    },
    onEvent(handler) {
      handlers.add(handler);
      return () => handlers.delete(handler);
    },
    async pickFolder() {
      return (await invoke<string | null>("pick_folder")) ?? null;
    },
    async pickPackageFile() {
      return (await invoke<string | null>("pick_package_file")) ?? null;
    },
    async pickResourcePackage() {
      return (await invoke<string | null>("pick_resource_package")) ?? null;
    },
    async pickIdentityCard() {
      return (await invoke<string | null>("pick_identity_card")) ?? null;
    },
    async pickImageFile() {
      return (await invoke<string | null>("pick_image_file")) ?? null;
    },
    async pickDocumentFile() {
      return (await invoke<string | null>("pick_document_file")) ?? null;
    },
    async pickSaveFile(name) {
      return (await invoke<string | null>("pick_save_file", { name: name ?? null })) ?? null;
    },
    async openExternal(url) {
      await invoke("open_external", { url });
    },
    async notifySystem(title, body) {
      await invoke("notify_system", { title, body });
    },
    async print() {
      await invoke("print_window");
    },
    async pdfOfView(rect) {
      const bytes = await invoke<ArrayBuffer>("pdf_of_view", rect);
      return new Uint8Array(bytes);
    },
    async openWindow(workspaceId) {
      try {
        await invoke("open_window", { workspace: workspaceId });
      } catch (error) {
        throw toKernelError(error);
      }
    },
    close() {
      unlisten();
      handlers.clear();
    },
  };
}
