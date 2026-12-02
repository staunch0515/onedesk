// @vitest-environment jsdom
import "../../design/testing/jsdom-setup";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { createMockClient } from "../protocol/mock";
import { kernelLikeClient, renderInShell } from "../testing/harness";
import { RunAskDialog } from "./run-ask-dialog";

type Handler = (topic: string, payload?: unknown) => void;

function setup() {
  const mock = createMockClient({ fresh: true, quiet: true });
  const handlers = new Map<string, Handler[]>();
  const answer = vi.fn(async () => undefined);
  const client = kernelLikeClient(mock, {
    run: { ...mock.run, answer } as never,
    events: {
      subscribe: (topic: string, h: Handler) => {
        handlers.set(topic, [...(handlers.get(topic) ?? []), h]);
        return () => handlers.set(topic, (handlers.get(topic) ?? []).filter((x) => x !== h));
      },
    } as never,
  });
  renderInShell(client, <RunAskDialog />);
  const send = (topic: string, payload: unknown) => act(() => (handlers.get(topic) ?? []).forEach((h) => h(topic, payload)));
  return { answer, send };
}

describe("a running action asks the person (stage 4.5b)", () => {
  it("a password typed once goes back to the kernel with the ask id; the plugin's own fields too", async () => {
    const { answer, send } = setup();
    send("run.ask", { id: "a1", run: "r1", title: "Sign in to Fake", fields: [{ name: "user", label: "User name" }, { name: "password", label: "Password", secret: true, kind: "password" }] });
    expect(await screen.findByText("Sign in to Fake")).toBeTruthy();
    const password = screen.getByLabelText("Password") as HTMLInputElement;
    expect(password.type).toBe("password");
    expect(screen.getByText(/The plugin never sees it/)).toBeTruthy();
    const go = screen.getByRole("button", { name: "Continue" }) as HTMLButtonElement;
    expect(go.disabled).toBe(true);
    fireEvent.change(screen.getByLabelText("User name"), { target: { value: "ann" } });
    fireEvent.change(password, { target: { value: "secret!" } });
    fireEvent.click(go);
    await waitFor(() => expect(answer).toHaveBeenCalledWith("a1", { user: "ann", password: "secret!" }));
    expect(screen.queryByText("Sign in to Fake")).toBeNull();
  });

  it("cancel answers with no values; a closed question goes away by itself", async () => {
    const { answer, send } = setup();
    send("run.ask", { id: "a2", run: "r1", title: "Verification code", fields: [{ name: "code", label: "Code", secret: true, kind: "code" }] });
    fireEvent.click(await screen.findByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(answer).toHaveBeenCalledWith("a2", undefined));
    send("run.ask", { id: "a3", run: "r1", title: "Another code", fields: [{ name: "code", label: "Code", secret: true, kind: "code" }] });
    expect(await screen.findByText("Another code")).toBeTruthy();
    send("run.askClosed", { id: "a3" });
    await waitFor(() => expect(screen.queryByText("Another code")).toBeNull());
  });

  it("an external sign-in page opens in a new tab on the person's click, then waits", async () => {
    const { send } = setup();
    const open = vi.spyOn(window, "open").mockImplementation(() => null);
    send("run.ask", { id: "a4", run: "r1", title: "Sign in to Fake", fields: [], url: "https://fake.example/authorize?state=x" });
    fireEvent.click(await screen.findByRole("button", { name: "Open the sign-in page" }));
    expect(open).toHaveBeenCalledWith("https://fake.example/authorize?state=x", "_blank", "noopener");
    expect(screen.getByText("Waiting for you to finish signing in…")).toBeTruthy();
    send("run.askClosed", { id: "a4" });
    await waitFor(() => expect(screen.queryByText("Sign in to Fake")).toBeNull());
  });
});
