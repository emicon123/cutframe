import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { ErrorBoundary } from "react-error-boundary";
import { afterEach, describe, expect, it, vi } from "vitest";

import { t } from "@/i18n";

import { CrashScreen } from "./CrashScreen";

function Boom(): never {
  throw new Error("boom");
}

afterEach(() => {
  vi.restoreAllMocks();
});

describe("CrashScreen", () => {
  it("replaces a crashed tree and offers a working reload", async () => {
    // React prints the caught error and its stack; the test asserts the fallback instead.
    const consoleError = vi.spyOn(console, "error").mockImplementation(() => {});
    const onReload = vi.fn();

    render(
      <ErrorBoundary FallbackComponent={(props) => <CrashScreen {...props} onReload={onReload} />}>
        <Boom />
      </ErrorBoundary>,
    );

    expect(screen.getByRole("alert")).toBeInTheDocument();
    expect(screen.getByText(t.crash.title)).toBeInTheDocument();
    expect(screen.getByText("Error: boom")).toBeInTheDocument();

    await userEvent.click(screen.getByRole("button", { name: t.crash.reload }));

    expect(onReload).toHaveBeenCalledOnce();
    expect(consoleError).toHaveBeenCalled();
  });
});
