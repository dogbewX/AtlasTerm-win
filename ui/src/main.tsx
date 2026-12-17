import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "@xterm/xterm/css/xterm.css";
import "./styles/atlas-tokens.css";
import "./styles/app.css";
import { App } from "./App";
import { SessionsWindow } from "./screens/SessionsWindow";
import { SettingsWindow } from "./screens/SettingsWindow";

const rootEl = document.getElementById("root");
if (!rootEl) {
  throw new Error("Missing #root element");
}

const windowKind = new URLSearchParams(window.location.search).get("window");

function Root() {
  if (windowKind === "sessions") return <SessionsWindow />;
  if (windowKind === "settings") return <SettingsWindow />;
  return <App />;
}

createRoot(rootEl).render(
  <StrictMode>
    <Root />
  </StrictMode>,
);
