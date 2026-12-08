import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { loadTheme } from "./theme";

// Apply the saved theme before the first paint so launch never flashes the
// default Dark theme on the way to Light/Monochrome.
document.documentElement.dataset.theme = loadTheme();

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
