// Runs in the content process, where the document lives: reports a fullscreen request to
// the parent and enters or leaves fullscreen once the host has allowed it.
export class MixFullscreenChild extends JSWindowActorChild {
  receiveMessage(message) {
    const win = this.contentWindow;
    const windowUtils = win && win.windowUtils;
    if (message.name === "MixFullscreen:Entered") {
      if (!windowUtils) {
        this.sendAsyncMessage("MixFullscreen:Exit", {});
        return;
      }
      if (
        !windowUtils.handleFullscreenRequests() &&
        !win.document.fullscreenElement
      ) {
        // Nothing was pending to enter and the document is not fullscreen: tell the
        // parent to revert instead of leaving the host window in fullscreen.
        this.sendAsyncMessage("MixFullscreen:Exit", {});
      }
      return;
    }
    if (message.name === "MixFullscreen:Exited") {
      if (windowUtils && win.document.fullscreenElement) {
        windowUtils.exitFullscreen();
      }
    }
  }

  handleEvent(event) {
    try {
      if (!this.browsingContext) {
        return;
      }
    } catch (e) {
      return;
    }
    switch (event.type) {
      case "MozDOMFullscreen:Request":
        this.sendAsyncMessage("MixFullscreen:Request", {});
        break;
      case "MozDOMFullscreen:Entered":
      case "MozDOMFullscreen:Exited":
        if (this.contentWindow && this.contentWindow.document.fullscreenElement) {
          break;
        }
      // The document is no longer in fullscreen after this change; ask the parent to leave
      // fullscreen as well.
      // falls through
      case "MozDOMFullscreen:Exit":
        this.sendAsyncMessage("MixFullscreen:Exit", {});
        break;
    }
  }
}
