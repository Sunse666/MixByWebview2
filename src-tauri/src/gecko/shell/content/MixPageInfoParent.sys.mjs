// The parent side of the page info actor: measures the page for full-page captures and
// passes the favicon the page named and zoom requests to the host window.
export class MixPageInfoParent extends JSWindowActorParent {
  async getDimensions() {
    return this.sendQuery("dimensions");
  }

  receiveMessage(message) {
    const browser = this.browsingContext.top.embedderElement;
    if (!browser) {
      return;
    }
    const win =
      browser.documentGlobal ||
      (browser.ownerDocument && browser.ownerDocument.defaultView);
    if (!win) {
      return;
    }
    if (message.name === "shortcut") {
      const combo = message.data && message.data.combo;
      if (combo && typeof win.__mixShortcut === "function") {
        win.__mixShortcut(combo);
      }
      return;
    }
    if (message.name !== "icon" || !message.data || !message.data.url) {
      return;
    }
    const gBrowser = win.gBrowser;
    const tab = gBrowser && gBrowser.getTabForBrowser(browser);
    if (tab && typeof gBrowser.setIcon === "function") {
      gBrowser.setIcon(tab, message.data.url);
    }
  }
}
