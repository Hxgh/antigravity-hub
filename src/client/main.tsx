import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import App from "./App";
import { captureWebPairingTicket, clearLegacyWebAccessToken, isTauriRuntime } from "./api";
import { TooltipProvider } from "./components/ui/tooltip";
import { I18nProvider } from "./lib/i18n";
import { installMobileZoomGuards, registerPwaServiceWorker } from "./lib/pwa";
import { ThemeProvider } from "./lib/theme";
import { UiPrefsProvider } from "./lib/ui-prefs";
import "./index.css";

if (!isTauriRuntime()) {
  clearLegacyWebAccessToken();
  captureWebPairingTicket();
  if (import.meta.env.PROD) registerPwaServiceWorker();
  if (typeof document !== "undefined") {
    installMobileZoomGuards(document);
  }
}

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <ThemeProvider>
      <I18nProvider>
        <UiPrefsProvider>
          <TooltipProvider delayDuration={250}>
            <App />
          </TooltipProvider>
        </UiPrefsProvider>
      </I18nProvider>
    </ThemeProvider>
  </StrictMode>
);
