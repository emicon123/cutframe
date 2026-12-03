import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { ErrorBoundary } from "react-error-boundary";

import "./index.css";

import { App } from "./App";
import { CrashScreen } from "./features/notifications/CrashScreen";
import { logError } from "./ipc/errors";

const root = document.getElementById("root");
if (!root) throw new Error("#root element missing from index.html");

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
