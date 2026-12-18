import "./shell.css";

import { ErrorBoundary } from "./ErrorBoundary";
import { DraftSurface, draftSurface } from "./DraftSurface";
import { Companion } from "../screens/Companion";
import { ToastProvider } from "../ui";

export function App() {
  if (draftSurface) {
    return (
      <ErrorBoundary name="Draft">
        <DraftSurface />
      </ErrorBoundary>
    );
  }
  return (
    <ErrorBoundary name="Ghost">
      <ToastProvider>
        <Companion />
      </ToastProvider>
    </ErrorBoundary>
  );
}
