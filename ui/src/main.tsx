import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "@xterm/xterm/css/xterm.css";
import "./styles/atlas-tokens.css";
import "./styles/app.css";
import { App } from "./App";
import { SessionsWindow } from "./screens/SessionsWindow";

const rootEl = document.getElementById("root");
if (!rootEl) {
  throw new Error("Missing #root element");
}

const isSessionsWindow =
  new URLSearchParams(window.location.search).get("window") === "sessions";

createRoot(rootEl).render(
  <StrictMode>{isSessionsWindow ? <SessionsWindow /> : <App />}</StrictMode>,
);
