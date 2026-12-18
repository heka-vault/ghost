import "./shell.css";

import { ErrorBoundary } from "./ErrorBoundary";
import { DraftSurface, draftSurface } from "./DraftSurface";
import { DictationHome } from "../screens/DictationHome";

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
      <DictationHome />
    </ErrorBoundary>
  );
}
