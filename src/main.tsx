import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { loadFont } from "./fonts";
import { loadTheme } from "./theme";

// Apply the saved theme and font before the first paint so launch never
// flashes the defaults on the way to the chosen appearance.
document.documentElement.dataset.theme = loadTheme();
document.documentElement.dataset.font = loadFont();

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
