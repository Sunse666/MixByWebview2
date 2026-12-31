// The parent side of the fullscreen actor pair: turns a page's requestFullscreen into the
// runtime's remote-frame fullscreen state on the host window and reverts it on exit. The
// host has one remote <browser>; Firefox's own DOMFullscreen actors belong to the tabbrowser
// front end, which the host does not load.
export class MixFullscreenParent extends JSWindowActorParent {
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
    try {
      if (message.name === "MixFullscreen:Request") {
        win.windowUtils.remoteFrameFullscreenChanged(browser, false);
      } else if (message.name === "MixFullscreen:Exit") {
        win.windowUtils.remoteFrameFullscreenReverted();
      }
    } catch (e) {
      win.__mixLog?.(`fullscreen: ${e}`);
    }
  }
}
