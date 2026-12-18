import "./shell.css";

import { ErrorBoundary } from "./ErrorBoundary";
import { Companion } from "../screens/Companion";
import { ToastProvider } from "../ui";

export function App() {
  return (
    <ErrorBoundary name="Ghost">
      <ToastProvider>
        <Companion />
      </ToastProvider>
    </ErrorBoundary>
  );
}
