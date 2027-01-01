import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { ErrorBoundary } from "react-error-boundary";

import "./index.css";

import { App } from "./App";
import { CrashScreen } from "./features/notifications/CrashScreen";
import { logError } from "./ipc/errors";
import { applyTheme } from "./stores/themeStore";

const root = document.getElementById("root");
if (!root) throw new Error("#root element missing from index.html");

// Before the first render, so the other theme never flashes.
applyTheme();

// e2e builds only (`VITE_E2E=1`): the test hooks. A normal build drops this branch and the chunk.
if (import.meta.env.VITE_E2E === "1") void import("./e2e/hooks").then((hooks) => hooks.installE2EHooks());

createRoot(root, {
  // A render error the boundary below cannot catch still reaches the console instead of vanishing.
  onUncaughtError: (error) => logError(error),
}).render(
  <StrictMode>
    <ErrorBoundary FallbackComponent={CrashScreen} onError={logError}>
      <App />
    </ErrorBoundary>
  </StrictMode>,
);
