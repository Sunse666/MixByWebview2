// Runs in the content process, where the document lives: reports the size of the page and
// the favicon the page names.
export class MixPageInfoChild extends JSWindowActorChild {
  constructor() {
    super();
    this.lastIcon = "";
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
