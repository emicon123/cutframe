import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { type JobSummary, mockCommands } from "@/bindings";
import { t } from "@/i18n";
import { useAppStore } from "@/stores/appStore";
import { initialJobListState, useJobStore } from "@/stores/jobStore";

import { JobsMenu } from "./JobsMenu";

const job = (id: string, overrides: Partial<JobSummary> = {}): JobSummary => ({
  id,
  kind: "proxy",
  stage: "makingProxy",
  state: "running",
  progress: 0.426,
  subject: "clip.mov",
  ...overrides,
});

let revision = 0;
function setJobs(...jobs: JobSummary[]) {
  revision += 1;
  act(() => useJobStore.getState().applyList({ revision, jobs }));
}

const openMenu = () => fireEvent.click(screen.getByTestId("jobs-button"));

afterEach(() => {
  useJobStore.setState(initialJobListState);
  vi.restoreAllMocks();
});

describe("JobsMenu", () => {
  it("says that nothing runs, and hides the native preview only while open", () => {
    render(<JobsMenu />);
    const button = screen.getByTestId("jobs-button");
    expect(button).toHaveAccessibleName(t.jobs.button(0));
    expect(button).toHaveTextContent("");
    openMenu();
    expect(screen.getByTestId("jobs-list")).toHaveTextContent(t.jobs.empty);
    expect(useAppStore.getState().previewOccluders).toBe(1);
    fireEvent.keyDown(document.activeElement ?? document.body, { key: "Escape" });
    expect(screen.queryByTestId("jobs-list")).toBeNull();
    expect(useAppStore.getState().previewOccluders).toBe(0);
  });

  it("shows the count and a row per job with its state", () => {
    setJobs(
      job("a"),
      job("b", { state: "queued", progress: null, subject: null, stage: "renderingPreview" }),
      job("c", { state: "paused", progress: 0.1 }),
    );
    render(<JobsMenu />);
    expect(screen.getByTestId("jobs-button")).toHaveTextContent("3");
    openMenu();

    const running = within(screen.getByTestId("job-row-a"));
    expect(running.getByText(t.jobs.named(t.mediaBin.job.stages.makingProxy, "clip.mov"))).toBeVisible();
    expect(running.getByText(t.mediaBin.job.percent(42))).toBeVisible();
    expect(running.getByRole("progressbar")).toHaveAttribute("aria-valuenow", "42");

    const queued = within(screen.getByTestId("job-row-b"));
    expect(queued.getByText(t.mediaBin.job.stages.renderingPreview)).toBeVisible();
    expect(queued.getByText(t.jobs.queued)).toBeVisible();
    expect(queued.getByRole("progressbar")).not.toHaveAttribute("aria-valuenow");

    expect(within(screen.getByTestId("job-row-c")).getByText(t.jobs.paused)).toBeVisible();
  });

  it("follows progress and the end of a job", () => {
    setJobs(job("a"));
    render(<JobsMenu />);
    openMenu();
    act(() => useJobStore.getState().applyProgress({ jobId: "a", stage: "makingProxy", progress: 0.9 }));
    expect(screen.getByText(t.mediaBin.job.percent(90))).toBeVisible();
    setJobs();
    expect(screen.getByTestId("jobs-list")).toHaveTextContent(t.jobs.empty);
  });

  it("cancels one job, waits for it to leave the list and keeps the focus inside", async () => {
    const cancelled: string[] = [];
    mockCommands({ cancelJob: ({ id }) => (cancelled.push(id), null) });
    setJobs(job("a"), job("b"));
    render(<JobsMenu />);
    openMenu();
    const button = screen.getByTestId("job-cancel-b");
    button.focus();
    fireEvent.click(button);
    await waitFor(() => expect(cancelled).toEqual(["b"]));
    expect(button).toBeDisabled();
    expect(button).toHaveTextContent(t.mediaBin.job.cancelling);
    expect(screen.getByTestId("job-cancel-a")).toBeEnabled();
    expect(screen.getByTestId("jobs-list")).toHaveFocus();
  });

  it("offers Cancel again when the command failed", async () => {
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    mockCommands({
      // eslint-disable-next-line @typescript-eslint/prefer-promise-reject-errors -- Tauri rejects with the IpcError
      cancelJob: () => Promise.reject({ kind: "internal", message: "no" }),
    });
    setJobs(job("a"));
    render(<JobsMenu />);
    openMenu();
    fireEvent.click(screen.getByTestId("job-cancel-a"));
    expect(screen.getByTestId("job-cancel-a")).toBeDisabled();
    await waitFor(() => expect(screen.getByTestId("job-cancel-a")).toBeEnabled());
  });
});
