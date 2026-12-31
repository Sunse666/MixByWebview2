// The parent side of the page info actor: measures the page for full-page captures and
// passes the favicon the page named to the host window's tab stand-in.
export class MixPageInfoParent extends JSWindowActorParent {
  async getDimensions() {
    return this.sendQuery("dimensions");
  }

  receiveMessage(message) {
    if (message.name !== "icon" || !message.data || !message.data.url) {
      return;
    }
    const browser = this.browsingContext.top.embedderElement;
    if (!browser) {
      return;
    }
    const win =
      browser.documentGlobal ||
      (browser.ownerDocument && browser.ownerDocument.defaultView);
    const gBrowser = win && win.gBrowser;
    const tab = gBrowser && gBrowser.getTabForBrowser(browser);
    if (tab && typeof gBrowser.setIcon === "function") {
      gBrowser.setIcon(tab, message.data.url);
    }
  }
}
