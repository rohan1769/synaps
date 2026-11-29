import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { CaptureWindow } from "./components/CaptureWindow";
import "@fontsource-variable/inter";
import "@fontsource-variable/jetbrains-mono";
import "./styles.css";

// One bundle, two windows: the quick-capture window loads index.html#capture.
const isCapture = window.location.hash === "#capture";

createRoot(document.getElementById("root")!).render(<StrictMode>{isCapture ? <CaptureWindow /> : <App />}</StrictMode>);
