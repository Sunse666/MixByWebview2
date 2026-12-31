// Runs in the content process, where the document lives: reports the size of the page,
// the favicon the page names, and Ctrl plus wheel zoom requests.
export class MixPageInfoChild extends JSWindowActorChild {
  constructor() {
    super();
    this.lastIcon = "";
    this.wheelAccum = 0;
    this.zoomWheelOn = false;
    this.onZoomWheel = event => {
      if (!event.isTrusted) {
        return;
      }
      if (!event.ctrlKey && !event.metaKey) {
        return;
      }
      event.preventDefault();
      this.wheelAccum += event.deltaY;
      if (Math.abs(this.wheelAccum) < 50) {
        return;
      }
      const combo = this.wheelAccum < 0 ? "ctrl+wheel-up" : "ctrl+wheel-down";
      this.wheelAccum = 0;
      this.sendAsyncMessage("shortcut", { combo });
    };
    this.watchZoomModifier = event => {
      if (!event.isTrusted) {
        return;
      }
      const held = Boolean(event.ctrlKey || event.metaKey);
      if (held === this.zoomWheelOn) {
        return;
      }
      this.zoomWheelOn = held;
      this.wheelAccum = 0;
      const win = this.contentWindow;
      if (!win) {
        return;
      }
      if (held) {
        win.addEventListener("wheel", this.onZoomWheel, { passive: false, capture: true });
      } else {
        win.removeEventListener("wheel", this.onZoomWheel, { capture: true });
      }
    };
    this.dropZoomWheel = () => {
      if (!this.zoomWheelOn) {
        return;
      }
      this.zoomWheelOn = false;
      this.wheelAccum = 0;
      const win = this.contentWindow;
      if (win) {
        win.removeEventListener("wheel", this.onZoomWheel, { capture: true });
      }
    };
  }

  actorCreated() {
    const win = this.contentWindow;
    if (!win) {
      return;
    }
    // The wheel listener is only attached while Control or Meta is held, the way the
    // injected forwarder does it, so ordinary scrolling stays on the passive path.
    win.addEventListener("keydown", this.watchZoomModifier, true);
    win.addEventListener("keyup", this.watchZoomModifier, true);
    win.addEventListener("blur", this.dropZoomWheel, true);
  }

  receiveMessage(message) {
    if (message.name !== "dimensions") {
      return null;
    }
    const win = this.contentWindow;
    const doc = win.document.documentElement;
    return {
      width: Math.max(doc.scrollWidth, win.innerWidth || 0),
      height: Math.max(doc.scrollHeight, win.innerHeight || 0),
    };
  }

  reportIcon(link) {
    if (!link || link.ownerDocument !== this.document) {
      return;
    }
    const rel = (link.rel || "").toLowerCase();
    // An empty href attribute would otherwise resolve to the document itself.
    if (!rel || !link.getAttribute("href")) {
      return;
    }
    const tokens = rel.split(/\s+/);
    const icon = tokens.includes("icon");
    const rich =
      tokens.includes("apple-touch-icon") ||
      tokens.includes("apple-touch-icon-precomposed");
    if ((!icon && !rich) || tokens.includes("mask-icon")) {
      return;
    }
    const url = link.href;
    if (!/^https?:/i.test(url) || url === this.lastIcon) {
      return;
    }
    this.lastIcon = url;
    this.sendAsyncMessage("icon", { url });
  }

  handleEvent(event) {
    if (event.type === "pageshow") {
      if (event.target === this.document && this.document) {
        for (const link of this.document.querySelectorAll(
          'link[rel~="icon"], link[rel~="apple-touch-icon"]'
        )) {
          this.reportIcon(link);
        }
      }
      return;
    }
    if (event.type === "pagehide") {
      if (event.target === this.document) {
        this.lastIcon = "";
        this.dropZoomWheel();
      }
      return;
    }
    if (event.type === "DOMHeadElementParsed") {
      if (event.target === this.document && this.document) {
        for (const link of this.document.querySelectorAll(
          'link[rel~="icon"], link[rel~="apple-touch-icon"]'
        )) {
          this.reportIcon(link);
        }
      }
      return;
    }
    this.reportIcon(event.target);
  }
}
