import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { TrayMenu } from "./components/TrayMenu";

const isTrayWindow = Boolean(
  (window as { __CONTEXTA_TRAY__?: boolean }).__CONTEXTA_TRAY__,
);

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>{isTrayWindow ? <TrayMenu /> : <App />}</React.StrictMode>,
);
