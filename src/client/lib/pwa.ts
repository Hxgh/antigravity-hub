export function registerPwaServiceWorker(): void {
  if (!window.isSecureContext || !("serviceWorker" in navigator)) return;

  void navigator.serviceWorker.register("/sw.js", { scope: "/", updateViaCache: "none" }).catch(() => {
    // The online app remains available if the browser restricts service workers.
  });
}

/** Prevents multi-touch pinch and Safari gesture zooming on mobile viewports. */
export function installMobileZoomGuards(doc: Document = document): () => void {
  const preventGesture = (event: Event) => {
    event.preventDefault();
  };
  const preventPinchTouch = (event: Event) => {
    if ("touches" in event && (event as TouchEvent).touches.length > 1) {
      event.preventDefault();
    }
  };

  const bindings: Array<[string, EventListener]> = [
    ["gesturestart", preventGesture],
    ["gesturechange", preventGesture],
    ["gestureend", preventGesture],
    ["touchstart", preventPinchTouch],
    ["touchmove", preventPinchTouch],
  ];

  const options: AddEventListenerOptions = { passive: false };
  for (const [eventName, handler] of bindings) {
    doc.addEventListener(eventName, handler, options);
  }

  return () => {
    for (const [eventName, handler] of bindings) {
      doc.removeEventListener(eventName, handler, options);
    }
  };
}
