import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";

import { type IpcError, mockCommands } from "@/bindings";
import { t } from "@/i18n";
import { useToastStore } from "@/stores/toastStore";
import { useUiStore } from "@/stores/uiStore";

import type { ProjectVersion } from "./versions";
import { VersionsDialog } from "./VersionsDialog";

const tv = t.versions;
const named: ProjectVersion = { id: "a", kind: "manual", name: "Intro", createdAtMs: 2_000, duration: 0 };
const auto: ProjectVersion = { id: "b", kind: "auto", name: "", createdAtMs: 1_000, duration: 0 };

let calls: string[] = [];
let failure: IpcError | null = null;

function setup(versions: ProjectVersion[]) {
  const answer = <T,>(call: string, value: T): T | Promise<T> => {
    calls.push(call);
    // Tauri rejects a failed command with the serialized `IpcError` itself, not an `Error`.
    // eslint-disable-next-line @typescript-eslint/prefer-promise-reject-errors -- see above
    return failure ? Promise.reject(failure) : value;
  };
  mockCommands({
    listProjectVersions: () => versions,
    createProjectVersion: ({ name }) => answer(`create ${name}`, { ...named, id: "new", name }),
    restoreProjectVersion: ({ id }) => answer(`restore ${id}`, null),
    deleteProjectVersion: ({ id }) => answer(`delete ${id}`, null),
  });
  useUiStore.setState({ versionsOpen: true });
  render(<VersionsDialog />);
}

const rows = () =>
  screen.queryAllByTestId("project-version").map((row) => row.querySelector("p")?.textContent);

beforeEach(() => {
  calls = [];
  failure = null;
  useToastStore.setState({ toasts: [] });
});

describe("VersionsDialog", () => {
  it("lists the versions and names the ones the app kept", async () => {
    setup([named, auto]);
    await waitFor(() => expect(rows()).toEqual(["Intro", tv.kinds.auto]));
  });

  it("keeps the project under a trimmed name", async () => {
    setup([]);
    await screen.findByText(tv.empty);
    const keep = screen.getByText<HTMLButtonElement>(tv.keep);
    const name = screen.getByLabelText<HTMLInputElement>(tv.name);
    fireEvent.change(name, { target: { value: "  " } });
    expect(keep.disabled).toBe(true);
    fireEvent.change(name, { target: { value: " Outro " } });
    fireEvent.click(keep);
    await waitFor(() => expect(rows()).toEqual(["Outro"]));
    expect(calls).toEqual(["create Outro"]);
    expect(name.value).toBe("");
  });

  it("restores without a question and says how to go back", async () => {
    setup([named]);
    fireEvent.click(await screen.findByLabelText(tv.restoreItem("Intro")));
    await waitFor(() => expect(useUiStore.getState().versionsOpen).toBe(false));
    expect(calls).toEqual(["restore a"]);
    expect(useToastStore.getState().toasts[0]).toMatchObject({
      text: tv.restored("Intro"),
      detail: tv.undoHint,
    });
  });

  it("deletes only after a second click", async () => {
    setup([named, auto]);
    fireEvent.click(await screen.findByLabelText(tv.deleteItem("Intro")));
    fireEvent.click(screen.getByText(tv.keepIt));
    expect(calls).toEqual([]);
    fireEvent.click(screen.getByLabelText(tv.deleteItem("Intro")));
    fireEvent.click(screen.getByText(tv.delete));
    await waitFor(() => expect(rows()).toEqual([tv.kinds.auto]));
    expect(calls).toEqual(["delete a"]);
  });

  it("shows a failure and stays open", async () => {
    setup([named]);
    failure = { kind: "io", message: "disk" };
    fireEvent.click(await screen.findByLabelText(tv.restoreItem("Intro")));
    expect((await screen.findByRole("alert")).textContent).toBe(t.errors.kinds.io);
    expect(useUiStore.getState().versionsOpen).toBe(true);
    expect(rows()).toEqual(["Intro"]);
  });
});
