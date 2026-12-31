// Stub for Firefox's browser window tracker. The host has one window of type
// navigator:browser, so the top window is the last one that is still open.
//
// Firefox skips popup windows by looking at window.toolbar, which is a BarProp: a window
// without a toolbar has window.toolbar.visible === false. The host window has no toolbar
// element, so that check would classify it as a popup and tabs.create would find no window.

export const BrowserWindowTracker = {
  getTopWindow() {
    let top = null;
    for (const win of Services.wm.getEnumerator("navigator:browser")) {
      if (win.closed) {
        continue;
      }
      top = win;
    }
    return top;
  },
};
