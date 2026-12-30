  // Diagnostic trace: one ui_log line from the top frame, so a page whose injected state
  // goes missing (bilibili.com's home page) leaves a record of whether this script ran in
  // its current document at all, and whether the ticks below outlived whatever replaced it.
  var __mixTrace = function (text) {
    try {
      if (!window.__TAURI_INTERNALS__ || !window.__TAURI_INTERNALS__.invoke) return false;
      window.__TAURI_INTERNALS__.invoke("ui_log", { message: String(text).slice(0, 300) }).catch(function () {});
      return true;
    } catch (error) {
      return false;
    }
  };
  var __mixUrl = function () {
    return (location.href || "").slice(0, 100);
  };
  var __mixBooted = false;
  var __mixBoot = function () {
    if (__mixBooted || window.top !== window) return;
    __mixBooted = __mixTrace(
      "forwarder boot ready=" + document.readyState +
      " root=" + (document.documentElement ? 1 : 0) + " url=" + __mixUrl()
    );
  };
  __mixBoot();
  if (!__mixBooted) {
    setTimeout(__mixBoot, 0);
    document.addEventListener("DOMContentLoaded", __mixBoot);
    window.addEventListener("load", __mixBoot);
  }

  let __mixDismiss = false;
  window.addEventListener("pointerdown", (event) => {
    // A page can dispatch this event itself; only a real click counts.
    if (!event.isTrusted || event.button !== 0 || __mixDismiss) return;
    __mixDismiss = true;
    setTimeout(() => { __mixDismiss = false; }, 100);
    __mixSend("shortcut", { combo: "pointerdown" }, "pointerdown");
  }, true);

(function () {
  var sendIcon = function () {
    try {
      var link = document.querySelector('link[rel~="icon"]');
      var href = link && link.href ? link.href : "";
      if (!href && location.protocol.startsWith("http")) {
        href = location.origin + "/favicon.ico";
      }
      if (!href) return;
      window.__TAURI_INTERNALS__.invoke("tab_icon", { url: href }).catch(function () {});
    } catch (error) {
      /* ignore */
    }
  };
  document.addEventListener("DOMContentLoaded", sendIcon);
  setTimeout(sendIcon, 1500);
})();

// Root overscroll-behavior workaround for WebKitGTK.
//
// WebKit (through at least 2.52) checks the root scroller's overscroll-behavior before it
// scrolls a wheel event: EventHandler::handleWheelEventInternal() filters the delta for
// propagation and returns true when the root view claims it blocks propagation (WebKit bug
// 281300, fixed after 2.52). A page whose html/body sets `overscroll-behavior: none` or
// `contain` - bilibili.com's home page does - therefore ignores every wheel tick completely,
// even though nothing is listening for wheel events. WebView2 handles the same rule
// correctly, so the override is limited to WebKit engines (their UA lacks Chrome/).
(function () {
  try {
  var ua = navigator.userAgent || "";
  if (ua.indexOf("AppleWebKit") < 0 || ua.indexOf("Chrome/") >= 0) return;

  var style = null;
  var observer = null;
  var watchedRoot = null;
  var watchedHead = null;
  var watchedBody = null;
  var reinstalled = false;

  // LocalFrameView::horizontal/verticalOverscrollBehavior() read these two longhands from
  // the root element's computed style. Setting them inline with priority keeps a page rule
  // (with or without !important) and an inline reset by the page from winning them back.
  var force = function (el) {
    if (!el || !el.style) return;
    var names = ["overscroll-behavior-x", "overscroll-behavior-y"];
    for (var i = 0; i < names.length; i++) {
      if (
        el.style.getPropertyValue(names[i]) !== "auto" ||
        el.style.getPropertyPriority(names[i]) !== "important"
      ) {
        el.style.setProperty(names[i], "auto", "important");
      }
    }
  };

  // Frameworks rewrite html/body style after load (theme switches do); put the override
  // back when that happens instead of trusting the one write at document start.
  var syncObservers = function () {
    var root = document.documentElement;
    if (!root || typeof MutationObserver !== "function") return;
    if (!observer) {
      observer = new MutationObserver(apply);
    }
    // A reopened document has a new root element; the observer has to follow it or the
    // page's next style write on html goes unseen.
    if (root !== watchedRoot) {
      watchedRoot = root;
      observer.observe(root, { attributes: true, attributeFilter: ["style"], childList: true });
    }
    if (document.head && document.head !== watchedHead) {
      watchedHead = document.head;
      observer.observe(watchedHead, { childList: true });
    }
    if (document.body && document.body !== watchedBody) {
      watchedBody = document.body;
      observer.observe(watchedBody, { attributes: true, attributeFilter: ["style"] });
    }
  };

  var apply = function () {
    var root = document.documentElement;
    if (!root) return;
    force(root);
    if (document.body) force(document.body);
    if (!style) {
      style = document.createElement("style");
      style.textContent =
        "html, body { overscroll-behavior: auto !important; overscroll-behavior-x: auto !important; overscroll-behavior-y: auto !important; }";
    }
    var host = document.head || root;
    if (style.parentNode !== host) host.appendChild(style);
    syncObservers();
  };

  apply();
  document.addEventListener("DOMContentLoaded", apply);
  window.addEventListener("load", apply);

  // bilibili.com's home page reopens its document shortly after load (document.open), which
  // replaces every node and drops every listener registered at document start: the
  // injected stylesheet, the inline override and the wheel listener below all vanish while
  // window properties and timers survive. A timer is the only thing that outlives that
  // reset, so a slow tick puts the override back when it goes missing.
  setInterval(function () {
    var root = document.documentElement;
    if (!root) return;
    if (
      root.style.getPropertyPriority("overscroll-behavior-y") !== "important" ||
      !style ||
      !style.isConnected
    ) {
      apply();
      if (!reinstalled) {
        reinstalled = true;
        __mixTrace(
          "forwarder reinstalled after document reset style=" +
          (style ? (style.isConnected ? "on" : "off") : "none") + " url=" + __mixUrl()
        );
      }
    }
  }, 1000);

  // Two slow pings: if a page loses this script's effects and the timer is gone too (no
  // "reinstalled" line follows), these lines show the last known state.
  var pings = 0;
  var ping = setInterval(function () {
    pings += 1;
    if (pings > 1) {
      clearInterval(ping);
      return;
    }
    if (window.top !== window) return;
    var root = document.documentElement;
    __mixTrace(
      "forwarder alive prio=" +
      (root ? root.style.getPropertyPriority("overscroll-behavior-y") || "-" : "-") +
      " style=" + (style ? (style.isConnected ? "on" : "off") : "none") +
      " ready=" + document.readyState + " url=" + __mixUrl()
    );
  }, 4000);
  } catch (error) {
    __mixTrace("forwarder overscroll error: " + (error && error.name) + ": " + (error && error.message));
  }
})();

// Wheel diagnosis and last-resort rescue for WebKit.
//
// A passive capture listener records where the wheel would scroll; on the next task, if
// nothing moved and the page did not call preventDefault(), the tick is applied when the
// box under the pointer (or the root scroller) can still scroll. The first wheel tick of
// each page is logged once through ui_log, as is the first later tick that had to be
// rescued, so mix.log shows whether DOM wheel events arrive at all, whether the engine
// moved the scroll position itself (moved=), whether the page cancelled the event
// (prevented=) and what the root scroller looked like. The listener is passive, so it
// never changes how the engine handles the event, and sits in the capture phase so a
// page that stops propagation does not hide its ticks from the rescue.
(function () {
  try {
  var ua = navigator.userAgent || "";
  if (ua.indexOf("AppleWebKit") < 0 || ua.indexOf("Chrome/") >= 0) return;
  if (window.top !== window) return;

  var seen = false;
  var reported = false;

  var rootBox = function () {
    return document.scrollingElement || document.documentElement;
  };

  var isScroller = function (el) {
    if (!el || el.nodeType !== 1) return false;
    if (el.scrollHeight <= el.clientHeight + 1) return false;
    var overflow = getComputedStyle(el).overflowY;
    return overflow === "auto" || overflow === "scroll" || overflow === "overlay";
  };

  // Scrollable boxes between the wheel target and the root, innermost first; the root
  // is the last entry so the same checks serve both.
  var snapshot = function (target) {
    var boxes = [];
    var el = target && target.nodeType === 1 ? target : null;
    while (el && el !== document.documentElement && el !== document.body) {
      if (isScroller(el)) boxes.push({ el: el, top: el.scrollTop });
      el = el.parentElement;
    }
    boxes.push({ root: true, el: rootBox(), top: window.scrollY || 0 });
    return boxes;
  };

  var moved = function (boxes) {
    for (var i = 0; i < boxes.length; i++) {
      var box = boxes[i];
      var top = box.root ? window.scrollY || 0 : box.el.scrollTop;
      if (top !== box.top) return true;
    }
    return false;
  };

  var canScroll = function (box, down) {
    var max = box.el.scrollHeight - (box.root ? window.innerHeight : box.el.clientHeight);
    if (max <= 1) return false;
    return down ? box.top < max - 1 : box.top > 1;
  };

  var blocksPropagation = function (el) {
    var cs = getComputedStyle(el);
    var value = cs.overscrollBehaviorY || cs.getPropertyValue("overscroll-behavior-y");
    return !!value && value !== "auto";
  };

  // The box the native handler would have scrolled: the first one that can still move
  // in that direction, unless one that cannot stops propagation by its own choice.
  var pick = function (boxes, down) {
    for (var i = 0; i < boxes.length; i++) {
      var box = boxes[i];
      if (box.root) return canScroll(box, down) ? box : null;
      if (!box.el.isConnected) continue;
      if (canScroll(box, down)) return box;
      if (blocksPropagation(box.el)) return null;
    }
    return null;
  };

  var scrollBox = function (box, amount) {
    if (box.root) {
      var max = Math.max(0, box.el.scrollHeight - window.innerHeight);
      var y = Math.max(0, Math.min(max, (window.scrollY || 0) + amount));
      window.scrollTo(window.scrollX || 0, y);
      return (window.scrollY || 0) !== box.top;
    }
    var limit = box.el.scrollHeight - box.el.clientHeight;
    box.el.scrollTop = Math.max(0, Math.min(limit, box.el.scrollTop + amount));
    return box.el.scrollTop !== box.top;
  };

  var describe = function (box) {
    if (!box) return "none";
    if (box.root) return "root";
    var el = box.el;
    return el.tagName.toLowerCase() + (el.id ? "#" + el.id : "");
  };

  var report = function (kind, event, target, boxes, delta, chosen, scrolled, movedNow) {
    try {
      var root = document.documentElement;
      var rootCs = getComputedStyle(root);
      var bodyCs = document.body ? getComputedStyle(document.body) : null;
      var value = function (cs, name) {
        if (!cs) return "-";
        return cs.getPropertyValue(name) || "-";
      };
      var tag = target && target.nodeType === 1 ? target.tagName.toLowerCase() : "-";
      if (target && target.id) tag += "#" + target.id;
      var text = [
        kind,
        "html-ob=" + value(rootCs, "overscroll-behavior-y"),
        "html-oy=" + value(rootCs, "overflow-y"),
        "body-ob=" + value(bodyCs, "overscroll-behavior-y"),
        "inline=" + ((root.getAttribute("style") || "").slice(0, 64) || "-"),
        "y=" + Math.round(boxes[boxes.length - 1].top),
        "now=" + Math.round(window.scrollY || 0),
        "max=" + Math.max(0, rootBox().scrollHeight - window.innerHeight),
        "sh=" + rootBox().scrollHeight + "/" + window.innerHeight,
        "delta=" + Math.round(delta) + "/" + event.deltaMode,
        "pick=" + describe(chosen),
        "boxes=" + boxes.length,
        "moved=" + (movedNow ? 1 : 0),
        "prevented=" + (event.defaultPrevented ? 1 : 0),
        "rescued=" + (scrolled ? 1 : 0),
        "target=" + tag,
        "ua=" + ua.slice(0, 96),
      ].join(" ");
      window.__TAURI_INTERNALS__.invoke("ui_log", { message: text.slice(0, 800) }).catch(function () {});
    } catch (error) {
      /* the report is diagnostic only */
    }
  };

  var onWheel = function (event) {
    if (event.ctrlKey || event.metaKey) return;
    if (event.deltaMode === 2) return;
    var delta = event.deltaY;
    if (!delta) return;
    if (event.deltaMode === 1) delta *= 40;
    var first = !seen;
    seen = true;
    var target = event.target;
    var boxes = snapshot(target);
    var down = delta > 0;
    setTimeout(function () {
      var movedNow = moved(boxes);
      var prevented = event.defaultPrevented;
      var box = null;
      var scrolled = false;
      if (!movedNow && !prevented) {
        box = pick(boxes, down);
        if (box) {
          var amount = Math.round(delta) || (down ? 1 : -1);
          scrolled = scrollBox(box, amount);
        }
      }
      if (!first) {
        if (reported) return;
        if (movedNow || prevented) return;
      }
      report(
        first ? "wheel seen" : "wheel drop",
        event,
        target,
        boxes,
        delta,
        box,
        scrolled,
        movedNow
      );
      if (!movedNow && !prevented) reported = true;
    }, 0);
  };

  var attach = function () {
    window.addEventListener("wheel", onWheel, { passive: true, capture: true });
  };

  attach();

  // A reopened document (document.open, as bilibili.com's home page does) drops the window
  // listener with every other listener registered at document start; a timer survives, and
  // registering the same function again is a no-op while the listener is still attached.
  // The root element changes identity on a reopen, which resets the once-per-document
  // report flags so the rebuilt page logs its own first tick.
  var lastRoot = document.documentElement;
  setInterval(function () {
    var root = document.documentElement;
    if (root && root !== lastRoot) {
      lastRoot = root;
      seen = false;
      reported = false;
    }
    attach();
  }, 1000);
  } catch (error) {
    __mixTrace("forwarder wheel error: " + (error && error.name) + ": " + (error && error.message));
  }
})();

// In-place page translation.
(function () {
  var nodes = [];
  // Every node this session changed, across all rounds, so restoring puts the whole page
  // back. `nodes` only holds the batch in flight and is rebuilt on every collect.
  var originals = [];
  var done = new WeakSet();
  var observer = null;
  var running = false;
  var timer = null;
  var totalApplied = 0;
  var totalSettled = 0;
  // Bumped whenever a run starts or stops, so answers from an abandoned run are ignored
  // instead of being written into the next one.
  var session = 0;

  var documents = function () {
    var list = [];
    var visit = function (doc) {
      if (!doc || !doc.body) return;
      list.push(doc);
      var frames = doc.querySelectorAll("iframe, frame");
      for (var i = 0; i < frames.length; i++) {
        try {
          // Iframes can hold iframes of their own; walk the whole same-origin tree.
          visit(frames[i].contentDocument);
        } catch (error) {
          /* cross origin */
        }
      }
    };
    visit(document);
    return list;
  };

  // Every tree that can hold text: the document body and the open shadow roots inside it,
  // nested ones included. A text walker does not descend into a shadow root on its own, so
  // each root is walked separately.
  var rootsOf = function (doc) {
    var roots = [];
    var visit = function (root) {
      roots.push(root);
      var walker = doc.createTreeWalker(root, NodeFilter.SHOW_ELEMENT);
      while (walker.nextNode()) {
        var host = walker.currentNode;
        if (host.shadowRoot) visit(host.shadowRoot);
      }
    };
    if (doc.body) visit(doc.body);
    return roots;
  };

  var collect = function () {
    nodes = [];
    // Identical strings share one request slot, and the answer is written to every node
    // that carries the string. Dropping the later nodes instead left every repeat of a
    // label - a menu entry, a button, a footer line - untranslated.
    var slots = new Map();
    var texts = [];
    var total = 0;
    var docs = documents();
    var full = false;
    var accept = function (node) {
      var text = node.nodeValue || "";
      if (text.trim().length < 2) return NodeFilter.FILTER_REJECT;
      var parent = node.parentElement;
      if (!parent) return NodeFilter.FILTER_REJECT;
      if (/^(SCRIPT|STYLE|NOSCRIPT|TEXTAREA|CODE|PRE|KBD|SAMP)$/.test(parent.tagName)) {
        return NodeFilter.FILTER_REJECT;
      }
      return NodeFilter.FILTER_ACCEPT;
    };

    for (var d = 0; d < docs.length && !full; d++) {
      var roots = rootsOf(docs[d]);
      for (var r = 0; r < roots.length && !full; r++) {
        var walker = docs[d].createTreeWalker(roots[r], NodeFilter.SHOW_TEXT, {
          acceptNode: accept,
        });

        while (walker.nextNode()) {
          var node = walker.currentNode;
          var text = node.nodeValue;
          if (done.has(node)) continue;
          var slot = slots.get(text);
          if (slot === undefined) {
            if (total + text.length > 6000) {
              full = true;
              break;
            }
            slot = texts.length;
            slots.set(text, slot);
            texts.push(text);
            total += text.length;
          }
          nodes.push({ node: node, original: text, slot: slot });
          if (nodes.length >= 400) {
            full = true;
            break;
          }
        }
      }
    }

    return texts;
  };

  var apply = function (translated) {
    var applied = 0;
    var settled = 0;
    for (var i = 0; i < nodes.length; i++) {
      var replacement = translated[nodes[i].slot];
      if (!replacement) continue;
      settled++;
      // The engine is handed trimmed text and answers without the surrounding whitespace;
      // putting it back keeps spaces, newlines and indentation that separate inline nodes.
      var raw = nodes[i].original;
      var withoutLead = raw.replace(/^\s+/, "");
      var lead = raw.slice(0, raw.length - withoutLead.length);
      var withoutTrail = withoutLead.replace(/\s+$/, "");
      var trail = withoutLead.slice(withoutTrail.length);
      var answer = lead + replacement.trim() + trail;
      if (answer === raw) {
        // Already in the target language: remember it was handled so later passes do not
        // keep asking the engine about it, but there is nothing to put back on restore.
        done.add(nodes[i].node);
        continue;
      }
      nodes[i].node.nodeValue = answer;
      done.add(nodes[i].node);
      originals.push({ node: nodes[i].node, original: raw });
      applied++;
    }
    return { applied: applied, settled: settled };
  };

  var restore = function () {
    for (var i = 0; i < originals.length; i++) {
      originals[i].node.nodeValue = originals[i].original;
    }
    originals = [];
    nodes = [];
    done = new WeakSet();
  };

  // Translates one batch and keeps going until no untouched text is left on the page.
  // `quiet` runs are the ones a DOM change triggers on an already translated page: finding
  // nothing new there is the ordinary case, not a failure worth reporting.
  var rounds = function (quiet, mine) {
    if (mine !== session) return;
    var texts = collect();
    if (!texts.length) {
      running = false;
      if (!quiet) {
        window.__TAURI_INTERNALS__.invoke("translate_done", {
          count: totalApplied,
          error:
            totalApplied === 0
              ? totalSettled === 0
                ? "no translatable text"
                : "already in the target language"
              : null,
        });
      }
      return;
    }

    window.__TAURI_INTERNALS__
      .invoke("translate_texts", { texts: texts })
      .then(function (translated) {
        // The reader may have restored the page while this request was in flight.
        if (mine !== session || !running) return;
        var result = apply(translated || []);
        totalApplied += result.applied;
        totalSettled += result.settled;
        if (result.settled === 0) {
          running = false;
          if (!quiet || totalApplied === 0) {
            window.__TAURI_INTERNALS__.invoke("translate_done", {
              count: totalApplied,
              error: totalApplied === 0 ? "translation returned nothing" : null,
            });
          }
          return;
        }
        setTimeout(function () {
          if (mine === session && running) rounds(quiet, mine);
        }, 50);
      })
      .catch(function (err) {
        if (mine !== session || !running) return;
        running = false;
        window.__TAURI_INTERNALS__.invoke("translate_done", {
          count: totalApplied,
          error: String(err),
        });
      });
  };

  var observeRoots = function () {
    if (!observer) return;
    var docs = documents();
    for (var i = 0; i < docs.length; i++) {
      var roots = rootsOf(docs[i]);
      for (var r = 0; r < roots.length; r++) {
        observer.observe(roots[r], { childList: true, subtree: true });
      }
    }
  };

  var watch = function () {
    if (observer) return;
    var notify = function () {
      if (timer) clearTimeout(timer);
      timer = setTimeout(function () {
        // Shadow roots attached after the observer started are picked up here.
        observeRoots();
        // A page that already shows a translation and only gained new nodes is normal:
        // translate the new text quietly so finding none left reports no failure.
        if (!running) {
          running = true;
          rounds(true, session);
        }
      }, 900);
    };
    observer = new MutationObserver(notify);
    observeRoots();
  };

  window.__mixStartTranslate = function () {
    if (running) return;
    session += 1;
    totalApplied = 0;
    totalSettled = 0;
    running = true;
    rounds(false, session);
    watch();
  };

  window.__mixStopTranslate = function () {
    session += 1;
    if (observer) {
      observer.disconnect();
      observer = null;
    }
    if (timer) clearTimeout(timer);
    running = false;
    restore();
    window.__TAURI_INTERNALS__.invoke("translate_done", { count: 0 });
  };

  window.__mixTranslate = { collect: collect, apply: apply, restore: restore };

  // Selection translation: the selection only exists here, so the menu command wakes this
  // block and the answer is shown in a bubble over the page. It used to open a third-party
  // translator page, which sent the text elsewhere and always answered in Chinese. The
  // words come with the command because the page cannot reach `i18n.js`.
  var selectionBubble = null;
  var MAX_SELECTION = 6000;
  var CHUNK_CHARS = 900;

  var removeSelectionBubble = function () {
    if (selectionBubble && selectionBubble.parentNode) {
      selectionBubble.parentNode.removeChild(selectionBubble);
    }
    selectionBubble = null;
  };

  var chunkSelection = function (text) {
    var chunks = [];
    // gaps[i] is the separator to put between chunks i and i + 1: a space where the cut
    // landed on whitespace, nothing where a run without spaces was cut between characters.
    var gaps = [];
    var rest = text.replace(/\s+/g, " ").trim();
    while (rest.length > CHUNK_CHARS) {
      var cut = rest.lastIndexOf(" ", CHUNK_CHARS);
      if (cut >= CHUNK_CHARS / 2) {
        chunks.push(rest.slice(0, cut));
        gaps.push(" ");
        rest = rest.slice(cut).replace(/^\s+/, "");
      } else {
        cut = CHUNK_CHARS;
        chunks.push(rest.slice(0, cut));
        gaps.push("");
        rest = rest.slice(cut).replace(/^\s+/, "");
      }
    }
    if (rest) chunks.push(rest);
    return { chunks: chunks, gaps: gaps };
  };

  var showSelectionBubble = function (text, words) {
    removeSelectionBubble();
    var rect = null;
    try {
      var selection = window.getSelection ? window.getSelection() : null;
      if (selection && selection.rangeCount > 0) {
        rect = selection.getRangeAt(0).getBoundingClientRect();
      }
    } catch (error) {
      /* no range */
    }
    var maxWidth = 360;
    var left = rect ? Math.min(window.innerWidth - maxWidth - 8, Math.max(8, rect.left)) : 16;
    var top = rect ? rect.bottom + 8 : 16;
    if (top > window.innerHeight - 140) top = rect ? Math.max(8, rect.top - 120) : 16;
    var bubble = document.createElement("div");
    bubble.id = "__mix-selection-translation";
    bubble.style.cssText =
      "position:fixed;left:" + Math.round(left) + "px;top:" + Math.round(top) + "px;" +
      "z-index:2147483647;max-width:" + maxWidth + "px;max-height:260px;overflow:auto;" +
      "padding:10px 30px 10px 12px;border-radius:10px;background:#202124;color:#e8eaed;" +
      "border:1px solid #4c8dff;box-shadow:0 4px 16px rgba(0,0,0,.35);" +
      "font:13px/1.5 system-ui,sans-serif;white-space:pre-wrap;word-break:break-word;";
    var close = document.createElement("button");
    close.type = "button";
    close.textContent = "\u00d7";
    close.title = (words && words.close) || "Close";
    close.style.cssText =
      "position:absolute;right:6px;top:4px;border:0;background:transparent;color:#9aa0a6;" +
      "font:16px/1 sans-serif;cursor:pointer;padding:4px;";
    close.addEventListener("click", function (event) {
      event.stopPropagation();
      removeSelectionBubble();
    });
    var body = document.createElement("div");
    body.textContent = text;
    bubble.appendChild(close);
    bubble.appendChild(body);
    (document.body || document.documentElement).appendChild(bubble);
    selectionBubble = bubble;
    return body;
  };

  window.__mixTranslateSelection = function (words) {
    var word = function (key, fallback) {
      return (words && words[key]) || fallback;
    };
    var selected = window.getSelection ? String(window.getSelection()) : "";
    if (!selected.trim()) selected = window.__mixContextSelection || "";
    var text = selected.trim();
    if (!text) {
      showSelectionBubble(word("nothing", "Nothing selected"), words);
      return;
    }
    var body = showSelectionBubble("\u2026", words);
    if (text.length > MAX_SELECTION) {
      body.textContent = word(
        "tooLong",
        "Selection is too long to translate (at most {max} characters)",
      ).replace("{max}", String(MAX_SELECTION));
      return;
    }
    if (!window.__TAURI_INTERNALS__ || !window.__TAURI_INTERNALS__.invoke) {
      body.textContent = word("unavailable", "Translation is unavailable");
      return;
    }
    var parts = chunkSelection(text);
    window.__TAURI_INTERNALS__
      .invoke("translate_texts", { texts: parts.chunks })
      .then(function (translated) {
        // The bubble may have been closed or replaced while the request was in flight.
        if (!body.parentNode) return;
        var list = translated || [];
        var answer = "";
        for (var i = 0; i < parts.chunks.length; i++) {
          if (i > 0) answer += parts.gaps[i - 1] || "";
          answer += list[i] || "";
        }
        answer = answer.trim();
        body.textContent = answer || word("empty", "translation returned nothing");
      })
      .catch(function (error) {
        if (!body.parentNode) return;
        var detail = String((error && (error.message || error.code)) || error || "");
        body.textContent = detail
          ? word("failed", "translation failed") + ": " + detail
          : word("failed", "translation failed");
      });
  };
})();

// Fullscreen video.
(function () {
  // The engine's own answer, read through the getter it was defined with and on the document
  // this script started with. A page that redefines the `fullscreenElement` property - or
  // `document` itself - cannot make this report a fullscreen that is not there, which is what
  // the browser relies on when it hides its own strip for one.
  var realDocument = document;
  var getter = function (name) {
    var descriptor = Object.getOwnPropertyDescriptor(Document.prototype, name);
    return descriptor && descriptor.get ? descriptor.get : null;
  };
  var elementOf = getter("fullscreenElement") || getter("webkitFullscreenElement");
  var visible = getter("visibilityState");

  var report = function () {
    var on = Boolean(elementOf && elementOf.call(realDocument));
    // Taking the strip away needs a signature; giving it back needs nothing.
    if (on) {
      __mixSend("page_fullscreen", { on: true }, "on");
    } else {
      window.__TAURI_INTERNALS__.invoke("page_fullscreen", { on: false }).catch(function () {});
    }
  };

  // Only the engine announces a change of fullscreen; a page that fires the event itself is
  // showing its own menu, or trying to make the browser hide its address bar.
  document.addEventListener("fullscreenchange", function (event) {
    if (event.isTrusted) report();
  });
  document.addEventListener("webkitfullscreenchange", function (event) {
    if (event.isTrusted) report();
  });
  // The tab is on screen again. The mark belongs to the tab that is showing, so the browser
  // has just dropped it and wants to know whether this page is still fullscreen.
  document.addEventListener("visibilitychange", function () {
    if (!visible || visible.call(realDocument) === "visible") report();
  });
  window.addEventListener("mix-fullscreen-query", report);
})();

// Picture-in-picture.
//
// The small window belongs to the platform, so a page can only say that it happened - which
// is all the browser needs to say something back. Both APIs are watched: the element one, and
// the document one a newer engine offers.
(function () {
  var tauri = window.__TAURI_INTERNALS__;
  if (!tauri || !tauri.invoke) return;
  var send = function (event) {
    if (event && !event.isTrusted) return;
    tauri.invoke("video_pip", {}).catch(function () {});
  };
  document.addEventListener("enterpictureinpicture", send);
  if ("documentPictureInPicture" in window && window.documentPictureInPicture) {
    window.documentPictureInPicture.addEventListener("enter", send);
  }
})();

// A small player bar over the video the pointer is on.
//
// Everything here exists because a browser is not a player. Picture-in-picture may only be
// started from a trusted click, and a click on the strip belongs to another webview - so the
// control has to live in the page. Once it does, the rest of what a player offers can live
// beside it, because these are all things the page's own <video> already knows how to do.
(function () {
  var cfg = window.__mixBrowsing || {};
  if (!cfg.pipButton) return;
  var tauri = window.__TAURI_INTERNALS__;
  if (!tauri || !tauri.invoke) return;

  // The page cannot reach `i18n.js`; the words come with `__mixBrowsing`.
  var WORDS = cfg.words || {};
  var word = function (key, fallback) {
    return WORDS[key] || fallback;
  };
  var LABEL = word("pip", "Picture-in-picture");
  var BAR_ID = "__mix-player";
  var RATES = [0.5, 0.75, 1, 1.25, 1.5, 2];

  var bar = null;
  var pipButton = null;
  var rateButton = null;
  var current = null;
  var placeTimer = null;
  var hideTimer = null;
  var shown = false;
  var hovering = false;
  // The video currently pinned to the bottom-right corner when the engine cannot open a
  // real picture-in-picture window (see `enterFloating`).
  var floating = null;

  var say = function (message) {
    tauri.invoke("ui_log", { message: message }).catch(function () {});
  };

  // WebKitGTK does not enable the Picture-in-Picture API (the CMake option is off for the
  // GTK port), so its build either lacks `requestPictureInPicture` or rejects it with
  // NotSupportedError. Anything a page can test is checked here; a call that still fails
  // falls back to the same in-page mini window.
  var canPip =
    typeof HTMLVideoElement.prototype.requestPictureInPicture === "function" &&
    document.pictureInPictureEnabled !== false;

  /// The site's own icon, as a url the media session will accept.
  ///
  /// The same lookup the tab strip uses: the declared icon when there is one, and
  /// `/favicon.ico` otherwise. Nothing is filtered by type: whether the platform can draw a
  /// given source is its decision, and skipping a site's icon because this code guessed wrong
  /// about the format would leave the window with nothing at all.
  var siteIcon = function () {
    var link = document.querySelector('link[rel~="icon"]');
    var href = link && link.href ? link.href : "";
    if (!href && location.protocol.indexOf("http") === 0) {
      href = location.origin + "/favicon.ico";
    }
    return href || "";
  };

  /// Gives the media session the site's icon, unless the page has already filled it in.
  ///
  /// The window draws whatever artwork the platform is handed, and only the page can hand it
  /// over. A page that set its own artwork knows best - a video site puts a cover there - so
  /// this only fills the empty case, where the window would otherwise show nothing at all.
  var dressMetadata = function () {
    if (!("mediaSession" in navigator) || typeof MediaMetadata !== "function") return;
    try {
      var held = navigator.mediaSession.metadata;
      var artwork = (held && held.artwork) || [];
      if (artwork.length) return;
      var icon = siteIcon();
      if (!icon) return;
      navigator.mediaSession.metadata = new MediaMetadata({
        title: (held && held.title) || document.title || "",
        artist: (held && held.artist) || location.hostname,
        album: (held && held.album) || "",
        artwork: [{ src: icon, sizes: "96x96" }],
      });
    } catch (error) {
      // A page can freeze its own media session; nothing here is worth failing over.
    }
  };

  // --- the bar ------------------------------------------------------------

  var label = function (text, title) {
    var node = document.createElement("button");
    node.type = "button";
    node.textContent = text;
    if (title) node.title = title;
    node.setAttribute("aria-label", title || text);
    return node;
  };

  var ensureBar = function () {
    if (bar && bar.isConnected) return bar;
    bar = document.createElement("div");
    bar.id = BAR_ID;
    bar.style.cssText = [
      "position:fixed",
      "z-index:2147483647",
      "display:flex",
      "align-items:center",
      "gap:2px",
      "padding:3px",
      "border-radius:8px",
      "background:rgba(16,18,20,.72)",
      "box-shadow:0 2px 8px rgba(0,0,0,.45)",
      "opacity:0",
      "transition:opacity .12s linear",
      "pointer-events:auto",
    ].join(";");

    var pip = label("\u25f1", LABEL);
    pip.addEventListener(
      "click",
      function (event) {
        event.stopPropagation();
        event.preventDefault();
        togglePip();
      },
      true,
    );
    // Never hidden: on an engine without the Picture-in-Picture API this button opens the
    // in-page floating player instead.
    pipButton = pip;
    if (floating) pip.textContent = "\u2715";

    rateButton = label("1x", word("speed", "Speed"));
    rateButton.style.minWidth = "34px";
    rateButton.addEventListener(
      "click",
      function (event) {
        event.stopPropagation();
        event.preventDefault();
        cycleRate();
      },
      true,
    );

    var quiet = label("\u266a", word("mute", "Mute"));
    quiet.addEventListener(
      "click",
      function (event) {
        event.stopPropagation();
        event.preventDefault();
        if (!current) return;
        current.muted = !current.muted;
        quiet.textContent = current.muted ? "\u2715" : "\u266a";
      },
      true,
    );

    // Only offered for a plain file. A segmented stream answers one segment, which is not the
    // video, and a row that produced a file that will not play would be worse than no row.
    var save = label("\u2b07", word("save", "Save the video file"));
    save.addEventListener(
      "click",
      function (event) {
        event.stopPropagation();
        event.preventDefault();
        saveVideo();
      },
      true,
    );

    [pip, rateButton, quiet, save].forEach(function (node) {
      node.style.cssText =
        "width:26px;height:26px;padding:0;border:0;border-radius:6px;background:transparent;" +
        "color:#fff;cursor:pointer;font:13px/1 system-ui,sans-serif;display:grid;place-items:center";
      bar.append(node);
    });

    // The page decides what a press on top of its video means; none of it belongs here.
    ["pointerdown", "mousedown", "mouseup", "dblclick"].forEach(function (name) {
      bar.addEventListener(
        name,
        function (event) {
          event.stopPropagation();
        },
        true,
      );
    });

    // Not `documentElement`: an initialization script runs before the parser has made one, so
    // the first placement would throw on a null parent.
    (document.body || document.documentElement || document).append(bar);
    return bar;
  };

  // The inline properties a floating video overrides, saved so leaving the mini window
  // puts the page's own layout back exactly.
  var FLOAT_PROPS = [
    "position",
    "inset",
    "top",
    "right",
    "bottom",
    "left",
    "width",
    "height",
    "min-width",
    "min-height",
    "max-width",
    "max-height",
    "margin",
    "transform",
    "z-index",
    "border-radius",
    "box-shadow",
    "background",
    "object-fit",
  ];

  var setImportant = function (node, name, value) {
    node.style.setProperty(name, value, "important");
  };

  /// Pins the video in a small floating frame at the bottom-right of the page.
  ///
  /// This is the fallback for engines that advertise no picture-in-picture window. The same
  /// video element is moved visually with fixed positioning, native controls are turned on
  /// so it can still be played and muted, and the page keeps scrolling behind it. Pressing
  /// the button again restores every inline property that was overridden.
  var enterFloating = function (video) {
    if (!video || !video.isConnected) return;
    exitFloating();
    var box = video.getBoundingClientRect();
    var ratio = box.width > 0 && box.height > 0 ? box.height / box.width : 9 / 16;
    var width = Math.round(Math.min(360, Math.max(200, window.innerWidth * 0.4)));
    var height = Math.round(width * ratio);
    var saved = [];
    for (var i = 0; i < FLOAT_PROPS.length; i += 1) {
      var name = FLOAT_PROPS[i];
      saved.push({
        name: name,
        value: video.style.getPropertyValue(name),
        priority: video.style.getPropertyPriority(name),
      });
    }
    floating = { video: video, saved: saved, controls: video.controls };
    setImportant(video, "position", "fixed");
    setImportant(video, "inset", "auto");
    setImportant(video, "top", "auto");
    setImportant(video, "left", "auto");
    setImportant(video, "right", "16px");
    setImportant(video, "bottom", "16px");
    setImportant(video, "width", width + "px");
    setImportant(video, "height", height + "px");
    setImportant(video, "min-width", "0");
    setImportant(video, "min-height", "0");
    setImportant(video, "max-width", "none");
    setImportant(video, "max-height", "none");
    setImportant(video, "margin", "0");
    setImportant(video, "transform", "none");
    setImportant(video, "z-index", "2147483646");
    setImportant(video, "border-radius", "10px");
    setImportant(video, "box-shadow", "0 8px 28px rgba(0,0,0,.55)");
    setImportant(video, "background", "#000");
    setImportant(video, "object-fit", "contain");
    try {
      video.controls = true;
    } catch (error) {
      /* native controls are a convenience; playback still works without them */
    }
    if (pipButton) pipButton.textContent = "\u2715";
    say("pip: showing the video in the page's floating corner (no picture-in-picture API)");
    soon();
  };

  /// Takes the video out of the floating corner and restores its inline styles.
  var exitFloating = function () {
    if (!floating) return;
    var video = floating.video;
    var saved = floating.saved;
    if (video && video.isConnected) {
      for (var i = 0; i < saved.length; i += 1) {
        var prop = saved[i];
        if (prop.value) video.style.setProperty(prop.name, prop.value, prop.priority);
        else video.style.removeProperty(prop.name);
      }
      try {
        video.controls = floating.controls;
      } catch (error) {
        /* ignore */
      }
    }
    floating = null;
    if (pipButton) pipButton.textContent = "\u25f1";
    soon();
  };

  var togglePip = function () {
    if (!current) return;
    if (floating) {
      exitFloating();
      return;
    }
    if (document.pictureInPictureElement) {
      document.exitPictureInPicture().catch(function () {});
      return;
    }
    if (!canPip) {
      enterFloating(current);
      return;
    }
    dressMetadata();
    var fallback = function (error) {
      say(
        "pip refused: " +
          ((error && error.name) || "") +
          " " +
          ((error && error.message) || ""),
      );
      if (current && current.isConnected) enterFloating(current);
    };
    var started = null;
    try {
      // Called from inside the click, which is what the engine requires.
      started = current.requestPictureInPicture();
    } catch (error) {
      fallback(error);
      return;
    }
    if (started && typeof started.then === "function") {
      started.then(undefined, fallback);
    } else if (!started) {
      fallback(null);
    }
  };

  var cycleRate = function () {
    if (!current) return;
    var at = RATES.indexOf(current.playbackRate);
    var next = RATES[(at + 1) % RATES.length];
    current.playbackRate = next;
    if (rateButton) rateButton.textContent = next === 1 ? "1x" : next + "x";
  };

  /// Says something in the page, for a reader who is looking at the page.
  ///
  /// `say` writes to the log, which nobody watching a video will read. Every refusal on this
  /// bar used to be one of those - a download that did nothing at all and left no trace the
  /// reader could see.
  var notify = function (text) {
    var pill = document.createElement("div");
    pill.textContent = text;
    pill.style.cssText = [
      "position:fixed",
      "left:50%",
      "bottom:48px",
      "transform:translateX(-50%)",
      "z-index:2147483647",
      "padding:8px 16px",
      "border-radius:10px",
      "background:rgba(24,26,28,.94)",
      "color:#e8eaed",
      "border:1px solid rgba(255,255,255,.16)",
      "font:13px/1.4 system-ui,sans-serif",
      "pointer-events:none",
      "max-width:70vw",
    ].join(";");
    (document.body || document.documentElement).append(pill);
    setTimeout(function () {
      if (pill.parentNode) pill.parentNode.removeChild(pill);
    }, 3200);
  };

  var saveVideo = function () {
    var video = current;
    if (!video) return;
    var src = video.currentSrc || video.src || "";
    if (!src) {
      notify(word("noAddress", "This video has no address to save."));
      return;
    }
    // A page that assembles its own stream gives it a `blob:` address, and that address
    // answers only inside the page. There is no file behind it to fetch, so the honest thing
    // is to say that rather than start a download that would fail or save nonsense.
    //
    // One site is the exception, because it is the one this was reported for: a bilibili
    // watch page always answers a blob and always has a real file behind it, reachable
    // through the site's own playurl endpoint. The backend derives the address from the tab,
    // so nothing about the video is taken from here.
    if (src.indexOf("blob:") === 0 || src.indexOf("data:") === 0) {
      if (isBiliPage()) {
        saveBili();
        return;
      }
      notify(word("streamed", "This video is streamed in pieces, so there is no single file to save."));
      say("save refused: blob or inline source");
      return;
    }
    var name = (src.split("/").pop() || "video").split("?")[0];
    notify(word("saving", "Saving {name}\u2026").replace("{name}", name));
    // Signed for this address: the backend fetches it from the browser's own process, with
    // this tab's cookies, so it has to be the one the person pressed save on.
    __mixSend("video_download", { url: src, fileName: name }, src).then(
      function () {
        notify(word("saved", "Saved to the downloads folder."));
      },
      function (error) {
        var detail = (error && (error.message || error.code)) || String(error);
        notify(word("couldNotSave", "Could not save: {detail}").replace("{detail}", detail));
        say("save video failed: " + detail);
      },
    );
  };

  /// Whether this page is a bilibili video, where a blob address does have a file behind it.
  var isBiliPage = function () {
    return /(^|\.)bilibili\.com$/i.test(location.hostname) &&
      location.pathname.indexOf("/video/") === 0;
  };

  /// Asks the backend for the file behind a bilibili watch page.
  ///
  /// The address is derived there, not here: the playurl endpoint has to be asked with the
  /// reader's own cookies to get the quality they are entitled to, and a page cannot read
  /// those. Nothing is passed but "the tab I am", so a page cannot ask for a video it is not
  /// showing.
  var saveBili = function () {
    notify(word("working", "Working out the address\u2026"));
    __mixSend("bili_download", {}, "save").then(
      function (target) {
        notify(word("downloading", "Downloading to {target}\u2026").replace("{target}", target || word("downloadsFolder", "the downloads folder")));
      },
      function (error) {
        var detail = (error && (error.message || error.code)) || String(error);
        notify(word("couldNotSave", "Could not save: {detail}").replace("{detail}", detail));
        say("bili save failed: " + detail);
      },
    );
  };

  /// The video a reader would call "the video": visible, ready, and the biggest one.
  ///
  /// Not "the one that is playing". A reader who paused and then wants it out of the way is
  /// asking for exactly this. What is excluded is a video that has never loaded anything: a
  /// page leaves those in the document as placeholders, and they are the ones that would make
  /// the bar point at nothing.
  var pick = function () {
    // While a video sits in the floating corner it stays the one the bar belongs to, so
    // another larger video on the page cannot take the button away from it.
    if (floating) {
      if (floating.video && floating.video.isConnected) return floating.video;
      exitFloating();
    }
    var best = null;
    var bestArea = 0;
    var videos = document.querySelectorAll("video");
    for (var i = 0; i < videos.length; i += 1) {
      var video = videos[i];
      // `readyState` has to be 1 rather than 2: a paused video drops back to HAVE_METADATA,
      // so a threshold of 2 excluded exactly the case this is for.
      if (video.readyState < 1) continue;
      if (video.ended) continue;
      if (video === document.pictureInPictureElement) continue;
      var box = video.getBoundingClientRect();
      if (box.width < 160 || box.height < 90) continue;
      if (box.right < 0 || box.bottom < 0) continue;
      if (box.left > window.innerWidth || box.top > window.innerHeight) continue;
      var area = box.width * box.height;
      if (area > bestArea) {
        bestArea = area;
        best = video;
      }
    }
    return best;
  };

  var show = function () {
    if (!bar) return;
    clearTimeout(hideTimer);
    hideTimer = null;
    shown = true;
    bar.style.opacity = "1";
  };

  var fade = function () {
    clearTimeout(hideTimer);
    hideTimer = setTimeout(function () {
      hideTimer = null;
      if (bar && !hovering) {
        shown = false;
        bar.style.opacity = "0";
      }
    }, 900);
  };

  var place = function () {
    placeTimer = null;
    var video = pick();
    if (!video) {
      current = null;
      hovering = false;
      watch(null);
      if (bar) bar.style.opacity = "0";
      return;
    }
    var changed = video !== current;
    current = video;
    watch(video);
    ensureBar();
    if (rateButton) {
      rateButton.textContent = video.playbackRate === 1 ? "1x" : video.playbackRate + "x";
    }
    var box = video.getBoundingClientRect();
    var width = bar.offsetWidth || 128;
    // Inside the video's top-right corner: a page that clips its own overflow would cut a bar
    // hanging off the edge, and a video that fills the window has no outside.
    var inset = 10;
    var left = Math.min(Math.max(box.left + box.width - width - inset, 4), window.innerWidth - width - 4);
    var top = Math.min(Math.max(box.top + inset, 4), window.innerHeight - 34);
    bar.style.left = Math.round(left) + "px";
    bar.style.top = Math.round(top) + "px";

    // Drawn once when a video starts, and after that only while the pointer is near it.
    if (changed) show();
    else if (hovering) show();
  };

  /// Whether the pointer is in the region the bar occupies.
  var near = function (x, y) {
    if (!current) return false;
    var box = current.getBoundingClientRect();
    var width = (bar && bar.offsetWidth) || 128;
    return (
      x >= box.right - width - 40 &&
      x <= box.right + 10 &&
      y >= box.top - 10 &&
      y <= box.top + 60
    );
  };

  var soon = function () {
    if (placeTimer) return;
    placeTimer = requestAnimationFrame(place);
  };

  /// Follows the one video the bar is on, so a player that changes size under a pointer
  /// that is not moving - its own fullscreen button, a page that animates its player - is
  /// still noticed.
  var sizeWatcher = typeof ResizeObserver === "function" ? new ResizeObserver(soon) : null;
  var watched = null;
  var watch = function (video) {
    if (!sizeWatcher || video === watched) return;
    if (watched) sizeWatcher.unobserve(watched);
    watched = video;
    if (video) sizeWatcher.observe(video);
  };

  window.addEventListener("resize", soon, { passive: true });
  document.addEventListener("scroll", soon, { passive: true, capture: true });
  document.addEventListener(
    "pointermove",
    function (event) {
      // Every move, not only the ones that cross the edge of the bar: nothing polls any
      // more, so this is what notices that the video has moved or that a new one appeared.
      soon();
      var inside = near(event.clientX, event.clientY);
      if (inside === hovering) return;
      hovering = inside;
      if (inside) show();
      else if (shown) fade();
    },
    { passive: true, capture: true },
  );
  document.addEventListener("mouseleave", function () {
    hovering = false;
    if (shown) fade();
  });
  ["play", "pause", "ended", "loadedmetadata", "loadeddata", "emptied", "ratechange", "resize"].forEach(
    function (name) {
      document.addEventListener(
        name,
        function (event) {
          if (!event.target || event.target.tagName !== "VIDEO") return;
          if (floating && event.target === floating.video && (name === "ended" || name === "emptied")) {
            exitFloating();
          }
          if (name !== "ended" && name !== "emptied") current = null;
          if (name === "play" || name === "pause" || name === "loadedmetadata") dressMetadata();
          soon();
        },
        true,
      );
    },
  );
  // Nothing watches the document and nothing polls. Both used to: a `MutationObserver` on
  // the whole tree and a 250 ms timer, in every frame of every page, because this script is
  // injected into all of them. A page that keeps re-rendering itself - a feed, a chat - paid
  // for a callback per mutation in each frame, and every frame ran `pick` four times a
  // second whether it had a video or not. The bar now follows what a reader does: the
  // pointer moving, the page scrolling or resizing, the video reporting a change, and the
  // video it is on changing size.
  document.addEventListener("enterpictureinpicture", function () {
    hovering = false;
    shown = false;
    if (bar) bar.style.opacity = "0";
  });
  soon();
})();


// Keyboard control for the video the pointer is on.
//
// The browser has no player of its own, so a video only answers the keys a site chose to
// implement - and on most sites that is nothing beyond the space bar. These are the keys a
// desktop player has always had.
//
// Scoped to the video under the pointer, or the one holding the keyboard focus. A page has
// its own use for every one of these keys - a search box, a scroll, a site's own shortcut -
// and answering them everywhere would be taking the page's keyboard away. A reader with the
// pointer resting on a playing video is asking for that video.
//
// Every handled key is stopped in the capture phase, so a site's own handler never sees a
// press that was answered here: space plays and pauses in this browser, and a page that also
// listens for space would otherwise toggle it a second time and undo it.
(function () {
  var cfg = window.__mixBrowsing || {};
  if (!cfg.videoKeys) return;

  var STEP = 10;
  var VOLUME_STEP = 0.1;
  var pointer = { x: -1, y: -1 };

  document.addEventListener(
    "pointermove",
    function (event) {
      pointer.x = event.clientX;
      pointer.y = event.clientY;
    },
    { passive: true, capture: true },
  );
  document.addEventListener(
    "mouseleave",
    function () {
      pointer.x = -1;
      pointer.y = -1;
    },
    { passive: true, capture: true },
  );

  var inside = function (video) {
    if (!video) return false;
    var box = video.getBoundingClientRect();
    if (box.width < 2 || box.height < 2) return false;
    return (
      pointer.x >= box.left &&
      pointer.x <= box.right &&
      pointer.y >= box.top &&
      pointer.y <= box.bottom
    );
  };

  /// The video these keys belong to: the one under the pointer, else the focused one.
  var target = function () {
    var focused = document.activeElement;
    if (focused && focused.tagName === "VIDEO") return focused;
    var best = null;
    var bestArea = 0;
    var videos = document.querySelectorAll("video");
    for (var i = 0; i < videos.length; i += 1) {
      var video = videos[i];
      if (video.disablePictureInPicture && video.readyState === 0) continue;
      if (!inside(video)) continue;
      var box = video.getBoundingClientRect();
      var area = box.width * box.height;
      if (area > bestArea) {
        bestArea = area;
        best = video;
      }
    }
    return best;
  };

  /// Whether the press belongs to something else: a field, a modifier, or a key repeat.
  var belongsElsewhere = function (event) {
    if (event.ctrlKey || event.metaKey || event.altKey) return true;
    // A held key would run the step dozens of times a second, which is not a step.
    if (event.repeat) return true;
    var node = event.target;
    if (!node || !node.tagName) return false;
    var tag = node.tagName;
    if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return true;
    if (node.isContentEditable) return true;
    return false;
  };

  var seek = function (video, delta) {
    if (!isFinite(video.duration)) return;
    var wanted = video.currentTime + delta;
    video.currentTime = Math.min(Math.max(wanted, 0), Math.max(video.duration - 0.1, 0));
  };

  var volume = function (video, delta) {
    video.muted = false;
    video.volume = Math.min(Math.max(video.volume + delta, 0), 1);
  };

  document.addEventListener(
    "keydown",
    function (event) {
      if (belongsElsewhere(event)) return;
      var video = target();
      if (!video) return;

      var handled = true;
      switch (event.key) {
        case " ":
        case "Spacebar":
          if (video.paused) video.play().catch(function () {});
          else video.pause();
          break;
        case "ArrowLeft":
          seek(video, -STEP);
          break;
        case "ArrowRight":
          seek(video, STEP);
          break;
        case "ArrowUp":
          volume(video, VOLUME_STEP);
          break;
        case "ArrowDown":
          volume(video, -VOLUME_STEP);
          break;
        case "m":
        case "M":
          video.muted = !video.muted;
          break;
        case "f":
        case "F":
          if (document.fullscreenElement) document.exitFullscreen().catch(function () {});
          else if (video.requestFullscreen) video.requestFullscreen().catch(function () {});
          break;
        default:
          handled = false;
      }
      if (!handled) return;
      event.preventDefault();
      event.stopPropagation();
    },
    true,
  );
})();

// WebView2's own error page.
(function () {
  var check = function () {
    try {
      var text = document.body ? document.body.innerText || "" : "";
      var match = /ERR_[A-Z_]+/.exec(text);
      if (!match) return;
      window.__TAURI_INTERNALS__.invoke("page_failed", { code: match[0] }).catch(function () {});
    } catch (error) {
      /* ignore */
    }
  };
  document.addEventListener("DOMContentLoaded", function () {
    setTimeout(check, 600);
  });
})();

// Scroll position memory.
(function () {
  var timer = null;
  window.addEventListener("scroll", function () {
    if (timer) return;
    timer = setTimeout(function () {
      timer = null;
      window.__TAURI_INTERNALS__.invoke("tab_scroll", { y: window.scrollY }).catch(function () {});
    }, 400);
  }, { passive: true });
})();

// Keys forwarded while the address bar owns the keyboard.
(function () {
  var forward = function (kind, value) {
    var payload = kind === "type" ? { text: value } : { key: value };
    var command = kind === "type" ? "url_type" : "url_key";
    window.__TAURI_INTERNALS__.invoke(command, payload).catch(function () {});
  };

  var sink = null;
  var ensureSink = function () {
    if (sink) return sink;
    sink = document.createElement("textarea");
    sink.setAttribute("autocomplete", "off");
    sink.setAttribute("autocorrect", "off");
    sink.setAttribute("spellcheck", "false");
    sink.setAttribute("tabindex", "-1");
    sink.style.cssText =
      "position:fixed;left:-1000px;top:0;width:1px;height:1px;opacity:0;pointer-events:none;";
    (document.body || document.documentElement).appendChild(sink);
    var flush = function () {
      var text = sink.value;
      if (!text) return;
      sink.value = "";
      if (window.__mixUrlMode) forward("type", text);
    };
    sink.addEventListener("compositionend", flush);
    sink.addEventListener("input", function (event) {
      if (!event.isComposing) flush();
    });
    return sink;
  };

  window.addEventListener("mix-url-mode", function () {
    if (window.__mixUrlMode) {
      try {
        ensureSink().focus();
      } catch (error) {}
    } else if (sink) {
      sink.blur();
    }
  }, true);

  var EDIT_KEYS = {
    ArrowLeft: "left",
    ArrowRight: "right",
    ArrowUp: "up",
    ArrowDown: "down",
    Home: "home",
    End: "end",
    Delete: "delete"
  };

  window.addEventListener("keydown", function (event) {
    if (!window.__mixUrlMode) return;
    if (event.isComposing || event.keyCode === 229) return;
    var stop = function () {
      event.preventDefault();
      event.stopPropagation();
    };
    if ((event.ctrlKey || event.metaKey) && !event.altKey) {
      var combo = event.key.toLowerCase();
      if (combo === "a") {
        forward("key", "select-all");
        stop();
        return;
      }
      if (combo === "v" || combo === "c" || combo === "x") {
        forward("key", combo === "v" ? "paste" : combo);
        stop();
        return;
      }
      if (combo === "backspace") {
        forward("key", "delete-word");
        stop();
      }
      return;
    }
    if (event.altKey) return;
    if (event.key.length === 1) {
      forward("type", event.key);
      stop();
      return;
    }
    var edit = EDIT_KEYS[event.key];
    if (edit) {
      forward("key", edit);
      stop();
      return;
    }
    if (event.key === "Backspace") {
      forward("type", "\u0008");
      stop();
      return;
    }
    if (event.key === "Enter") {
      forward("key", "enter");
      stop();
      return;
    }
    if (event.key === "Escape") {
      forward("key", "escape");
      stop();
    }
  }, true);
})();

(function () {
  if (window.__mixKeys) return;
  window.__mixKeys = true;

  // What this script reports is the key combination a person pressed, never an action: the
  // backend decides what a combination means, from the settings, so no map in the page can
  // turn a key into a window action. `__mixBoundCombos` only says which combinations to
  // swallow and forward; a page that edits it can make the page drop its own keys and
  // nothing else.
  var comboOf = function (event) {
    var key = event.key.toLowerCase();
    var shift = event.shiftKey;
    // Ctrl+Shift+= arrives as "+": it is the zoom key on every keyboard, so it is spelled
    // the way the settings page spells it.
    if (key === "+") {
      key = "=";
      shift = false;
    }
    if (key === " ") key = "space";
    var parts = [];
    if (event.ctrlKey || event.metaKey) parts.push("ctrl");
    if (event.altKey) parts.push("alt");
    if (shift) parts.push("shift");
    parts.push(key);
    return parts.join("+");
  };

  var bound = function (combo) {
    var list = window.__mixBoundCombos;
    if (!list) return false;
    for (var index = 0; index < list.length; index += 1) {
      if (list[index] === combo) return true;
    }
    return false;
  };

  var report = function (payload, signed) {
    if (!window.__TAURI_INTERNALS__ || !window.__TAURI_INTERNALS__.invoke) return;
    // Opening the menu builds an overlay webview and offers what the page says was under
    // the pointer, so it follows a real right click; closing it again needs nothing.
    if (signed) {
      __mixSend("context_menu", { request: payload }, "open");
      return;
    }
    window.__TAURI_INTERNALS__.invoke("context_menu", { request: payload }).catch(function () {});
  };

  // Names the userscript loader collected through GM_registerMenuCommand. The menu runs in
  // another webview, so only the captions travel over IPC; the callbacks stay in this page.
  var scriptMenuCommands = function () {
    try {
      var host = window.top && window.top.__mixScriptMenu ? window.top : window;
      if (host.__mixScriptMenu) return host.__mixScriptMenu.list().slice(0, 20);
    } catch (error) {
      /* cross origin */
    }
    return null;
  };

  window.addEventListener("contextmenu", function (event) {
    // Only a real right click opens the app's menu. A page that dispatches this event
    // itself - to show its own menu, or to make the app show one - is left alone.
    if (!event.isTrusted) return;
    if (window.__mixGesturePending) {
      window.__mixGesturePending = false;
      event.preventDefault();
      return;
    }
    event.preventDefault();
    var link = event.target.closest ? event.target.closest("a") : null;
    var image = event.target.closest ? event.target.closest("img") : null;
    var selection = window.getSelection ? String(window.getSelection()) : "";
    // Kept whole for the selection translator: the menu payload is cut to 200 characters
    // because it only has to decide whether a row exists. A right click inside a
    // same-origin iframe is handled in that frame, while the translator runs in the top
    // document - hand the selection up so the bubble is not told nothing was selected.
    window.__mixContextSelection = selection || "";
    try {
      if (window.top && window.top !== window) {
        window.top.__mixContextSelection = selection || "";
      }
    } catch (error) {
      /* cross origin */
    }
    menuShownAt = Date.now();
    report({
      dismiss: false,
      x: Math.round(event.clientX),
      y: Math.round(event.clientY),
      link: link ? link.href : null,
      image: image ? (image.currentSrc || image.src) : null,
      selection: selection ? selection.slice(0, 200) : null,
      editable: !!(event.target.isContentEditable || /^(input|textarea)$/i.test(event.target.tagName || "")),
      scripts: scriptMenuCommands()
    }, true);
  }, true);

  var menuShownAt = 0;
  window.addEventListener("mousedown", function (event) {
    if (!event.isTrusted || Date.now() - menuShownAt > 8000) return;
    menuShownAt = 0;
    report({ dismiss: true });
  }, true);

  var pollPermission = function (invoke, id) {
    return new Promise(function (resolve) {
      var tries = 0;
      var tick = function () {
        invoke("permission_poll", { id: id }).then(function (value) {
          if (typeof value === "boolean") {
            resolve(value);
            return;
          }
          tries += 1;
          if (tries > 300) {
            resolve(false);
            return;
          }
          setTimeout(tick, 200);
        }).catch(function () { resolve(false); });
      };
      tick();
    });
  };

  var askPermission = function (kind) {
    var tauri = window.__TAURI_INTERNALS__;
    if (!tauri || !tauri.invoke) return Promise.resolve(false);
    var invoke = function (command, payload) { return tauri.invoke(command, payload); };
    // The origin is not sent: the command reads it from the webview that called it, because
    // a page that can name its own origin can ask for permission as somebody else.
    return invoke("permission_request", {
      kind: kind
    }).then(function (answer) {
      if (!answer) return false;
      if (typeof answer.allow === "boolean") return answer.allow;
      return pollPermission(invoke, answer.id);
    }).catch(function () { return false; });
  };

  if (navigator.mediaDevices && navigator.mediaDevices.getUserMedia) {
    var originalMedia = navigator.mediaDevices.getUserMedia.bind(navigator.mediaDevices);
    navigator.mediaDevices.getUserMedia = function (constraints) {
      var kind = constraints && constraints.video ? "camera" : "microphone";
      return askPermission(kind).then(function (allow) {
        if (!allow) throw new DOMException("Permission denied", "NotAllowedError");
        return originalMedia(constraints);
      });
    };
  }

  if (navigator.geolocation) {
    ["getCurrentPosition", "watchPosition"].forEach(function (name) {
      var original = navigator.geolocation[name].bind(navigator.geolocation);
      navigator.geolocation[name] = function (success, failure, options) {
        askPermission("geolocation").then(function (allow) {
          if (allow) return original(success, failure, options);
          if (failure) failure({ code: 1, message: "Permission denied" });
        });
      };
    });
  }

  if (window.Notification && Notification.requestPermission) {
    var originalNotify = Notification.requestPermission.bind(Notification);
    Notification.requestPermission = function (callback) {
      return askPermission("notifications").then(function (allow) {
        if (allow) return originalNotify(callback);
        var denied = "denied";
        if (callback) callback(denied);
        return denied;
      });
    };
  }

  // Window docking used to be collected here as well, as a fallback for a machine where
  // the global shortcut could not be registered. It is not coming back: this script runs
  // inside whatever page is open, so any site could move and resize the user's window by
  // pressing the keys itself. The strip has its own handler over a page we serve, and the
  // global shortcut covers the rest.
  window.addEventListener("keydown", function (event) {
    // A key pressed while an input method is composing belongs to the input method, not to
    // the browser's shortcuts. The address-bar handler has always checked this; this one did
    // not, and Escape is the case that matters: canceling a Chinese or Japanese candidate
    // list sends Escape, so the handler turned it into `close_overlay` and dismissing a
    // candidate closed the menu the reader was typing into. `keyCode === 229` is the older
    // spelling of the same state, still sent by some IMEs.
    if (event.isComposing || event.keyCode === 229) return;
    // Only a key a person pressed. A page can dispatch the same event itself, and did:
    // that was how any site could close the window or open another one.
    if (!event.isTrusted) return;
    var combo = comboOf(event);
    if (!bound(combo)) return;
    if (combo !== "escape") {
      event.preventDefault();
      event.stopPropagation();
    }
    __mixSend("shortcut", { combo: combo }, combo);
  }, true);

  // Ctrl and the wheel zoom natively otherwise, which leaves the app with a stale zoom:
  // the panel shows 100% and the per site level is never recorded. The scroll is
  // collected until it is worth one step, so a pinch does not run away.
  //
  // The listener may only be non-passive while Control or Meta is held: ordinary wheel
  // scrolling should stay on the passive path instead of passing through a listener that
  // can cancel it (and zooming has nothing to do with a wheel without the modifier).
  var wheelAccum = 0;
  var zoomWheel = function (event) {
    if (!event.isTrusted) return;
    if (!event.ctrlKey && !event.metaKey) return;
    event.preventDefault();
    wheelAccum += event.deltaY;
    if (Math.abs(wheelAccum) < 50) return;
    var step = wheelAccum < 0 ? "ctrl+wheel-up" : "ctrl+wheel-down";
    __mixSend("shortcut", { combo: step }, step);
    wheelAccum = 0;
  };
  var zoomWheelOn = false;
  var watchZoomModifier = function (event) {
    var held = Boolean(event.ctrlKey || event.metaKey);
    if (held === zoomWheelOn) return;
    zoomWheelOn = held;
    wheelAccum = 0;
    if (held) window.addEventListener("wheel", zoomWheel, { passive: false, capture: true });
    else window.removeEventListener("wheel", zoomWheel, { capture: true });
  };
  window.addEventListener("keydown", watchZoomModifier, true);
  window.addEventListener("keyup", watchZoomModifier, true);
  window.addEventListener("blur", function () {
    if (!zoomWheelOn) return;
    zoomWheelOn = false;
    wheelAccum = 0;
    window.removeEventListener("wheel", zoomWheel, { capture: true });
  });
})();

(function () {
  if (window.__mixGestureEngine) return;
  window.__mixGestureEngine = true;

  var cfg = window.__mixGestureConfig || {};
  var MAP = cfg.map || {};
  var THRESHOLD = cfg.threshold || 34;
  var COLOR = cfg.color || '#4c8dff';
  var WIDTH = cfg.width || 3;
  var TRAIL = cfg.trail !== false;
  var BLOCKED = String(cfg.blocked || '')
    .split(/[,\s]+/)
    .filter(Boolean);
  // The map in the config only decides what stays in this page: scrolling to the top or the
  // bottom is done here, and a pattern the reader switched off does nothing. Everything else
  // is reported as the pattern that was drawn, and the backend says what it means.
  function send(pattern) {
    var input = "gesture:" + pattern;
    __mixSend("shortcut", { combo: input }, input);
  }

  var host = location.hostname.replace(/^www\./, '').toLowerCase();
  var disabled =
    window.__mixGestures === false ||
    BLOCKED.some(function (entry) {
      var name = entry.replace(/^www\./, '').toLowerCase();
      return host === name || host.endsWith('.' + name);
    });
  var drawing = false;
  var dirs = [];
  var last = null;
  var fromX = 0;
  var fromY = 0;
  var canvas = null;
  var context = null;

  function trail() {
    if (canvas) return;
    canvas = document.createElement("canvas");
    canvas.style.cssText = "position:fixed;inset:0;width:100%;height:100%;z-index:2147483647;pointer-events:none;";
    canvas.width = window.innerWidth;
    canvas.height = window.innerHeight;
    context = canvas.getContext("2d");
    context.strokeStyle = COLOR;
    context.lineWidth = WIDTH;
    context.lineCap = "round";
    document.documentElement.appendChild(canvas);
  }

  function clearTrail() {
    if (canvas && canvas.parentNode) canvas.parentNode.removeChild(canvas);
    canvas = null;
    context = null;
  }

  window.addEventListener("mousedown", function (event) {
    if (disabled) return;
    if (!event.isTrusted) return;
    if (event.button !== 2) return;
    drawing = true;
    dirs = [];
    last = null;
    fromX = event.clientX;
    fromY = event.clientY;
    if (TRAIL) trail();
    if (context) { context.beginPath(); context.moveTo(fromX, fromY); }
  }, true);

  window.addEventListener("mousemove", function (event) {
    if (!drawing) return;
    if (context) { context.lineTo(event.clientX, event.clientY); context.stroke(); }
    var dx = event.clientX - fromX;
    var dy = event.clientY - fromY;
    if (Math.abs(dx) < THRESHOLD && Math.abs(dy) < THRESHOLD) return;
    var dir = Math.abs(dx) > Math.abs(dy) ? (dx > 0 ? "R" : "L") : dy > 0 ? "D" : "U";
    if (dir !== last) { dirs.push(dir); last = dir; }
    fromX = event.clientX;
    fromY = event.clientY;
  }, true);

  window.addEventListener("mouseup", function (event) {
    if (event.button !== 2 || !drawing) return;
    drawing = false;
    clearTrail();
    var pattern = dirs.join("");
    if (!pattern) return;
    event.preventDefault();
    event.stopPropagation();
    window.__mixGesturePending = true;
    var action = MAP[pattern];
    if (!action || action === "none") return;
    if (action === "scroll_top") {
      window.scrollTo({ top: 0, behavior: "smooth" });
      return;
    }
    if (action === "scroll_bottom") {
      window.scrollTo({ top: document.body.scrollHeight, behavior: "smooth" });
      return;
    }
    send(pattern);
  }, true);

  window.addEventListener("blur", function () { drawing = false; clearTrail(); });
})();


(function () {
  if (window.__mixSuperDragEngine) return;
  window.__mixSuperDragEngine = true;
  if (window.__mixSuperDrag === false) return;

  var cfg = window.__mixDragConfig || {};
  var WORDS = (window.__mixBrowsing || {}).words || {};
  var word = function (key, fallback) {
    return WORDS[key] || fallback;
  };
  var STEP = cfg.threshold || 28;
  var HINT = cfg.hint !== false;
  var MAP = cfg.map || { L: 'open', R: 'search', U: 'copy', D: 'save' };
  var drag = null;
  var badge = null;
  var lastAction = 0;

  function toast(text) {
    var pill = document.createElement('div');
    pill.textContent = text;
    pill.style.cssText =
      'position:fixed;left:50%;bottom:32px;transform:translateX(-50%);z-index:2147483647;' +
      'padding:6px 14px;border-radius:14px;background:#202124;color:#e8eaed;' +
      'border:1px solid #4c8dff;font:12px sans-serif;pointer-events:none;';
    document.documentElement.appendChild(pill);
    setTimeout(function () {
      if (pill.parentNode) pill.parentNode.removeChild(pill);
    }, 2200);
  }

  // What a person dragged and which way, never what it means: `tabs::resolve_drag` decides
  // that from the settings, and the backend refuses a report that is not signed for exactly
  // these four values.
  function report(dir, item) {
    var dragged = { url: item.url || '', text: item.text || '', linkText: item.linkText || '' };
    var args = { direction: dir, dragged: dragged };
    var pending = __mixSend(
      'drag_action',
      args,
      dir + '\n' + dragged.url + '\n' + dragged.text + '\n' + dragged.linkText
    );
    if (!pending) {
      toast(word('dragNoBridge', 'super drag: no bridge'));
      return;
    }
    pending.catch(function (error) {
      toast(word('dragFailed', 'super drag failed: {command}').replace('{command}', 'drag_action'));
      if (window.__TAURI_INTERNALS__.invoke) {
        window.__TAURI_INTERNALS__.invoke('ui_log', {
          message: 'super drag failed: drag_action -> ' + String(error),
        }).catch(function () {});
      }
    });
  }

  function linkOf(node) {
    if (!node || !node.closest) return null;
    var anchor = node.closest('a');
    if (anchor) {
      var href = anchor.href || anchor.getAttribute('data-href') || anchor.getAttribute('href') || '';
      return { element: anchor, href: href };
    }
    var holder = node.closest('[data-href],[data-url],[data-link]');
    if (holder) {
      return {
        element: holder,
        href:
          holder.getAttribute('data-href') ||
          holder.getAttribute('data-url') ||
          holder.getAttribute('data-link') ||
          '',
      };
    }
    return null;
  }

  function imageOf(node) {
    if (!node || !node.closest) return null;
    var image = node.closest('img');
    return image && image.src ? image : null;
  }

  function showBadge(mark) {
    if (!HINT) return;
    if (!badge) {
      badge = document.createElement('div');
      badge.style.cssText =
        'position:fixed;z-index:2147483647;pointer-events:none;padding:2px 8px;border-radius:10px;' +
        'background:#4c8dff;color:#fff;font:12px sans-serif;opacity:.92;';
      document.documentElement.appendChild(badge);
    }
    badge.textContent = mark;
  }

  function hideBadge() {
    if (badge && badge.parentNode) badge.parentNode.removeChild(badge);
    badge = null;
  }

  function sourceFromEvent(event) {
    var path = [];
    try {
      path = event.composedPath ? event.composedPath() : [];
    } catch (error) {}
    for (var index = 0; index < path.length; index += 1) {
      var node = path[index];
      if (!node || node.nodeType !== 1) continue;
      var found = pickSource(node, true);
      if (found) return found;
    }
    return sourceAtPoint(event.clientX, event.clientY, event.target);
  }

  function sourceAtPoint(x, y, fallbackTarget) {
    var stack = [];
    try {
      stack = document.elementsFromPoint(x, y) || [];
    } catch (error) {}
    for (var index = 0; index < stack.length; index += 1) {
      var found = pickSource(stack[index], true);
      if (found) return found;
    }
    return pickSource(fallbackTarget);
  }

  function pickSource(target, quiet) {
    var link = linkOf(target);
    if (link) {
      var label = String(link.element.textContent || '').trim().slice(0, 300);
      if (link.href) {
        return { url: link.href, text: '', linkText: label };
      }
      if (label) {
        return { url: '', text: label, linkText: label };
      }
    }
    var image = imageOf(target);
    if (image) {
      return { url: image.src, text: '', linkText: '' };
    }
    var selected = String(window.getSelection ? window.getSelection() : '').trim();
    if (selected) {
      return { url: '', text: selected, linkText: '' };
    }

    if (quiet) return null;
    var node = target;
    for (var depth = 0; depth < 6 && node && node.nodeType === 1; depth += 1) {
      var style = null;
      try {
        style = window.getComputedStyle(node);
      } catch (error) {}
      var looksClickable =
        (style && style.cursor === 'pointer') ||
        node.getAttribute('role') === 'link' ||
        node.hasAttribute('tabindex') ||
        node.hasAttribute('onclick');
      if (looksClickable) {
        var label = String(node.textContent || '').trim().slice(0, 120);
        if (label) {
          return { url: '', text: label, linkText: label };
        }
      }
      node = node.parentElement;
    }
    return null;
  }

  window.addEventListener('pointerdown', function (event) {
    // A drag is a person's: a page that fires its own pointerdown cannot start one.
    if (!event.isTrusted || event.button !== 0) return;
    var source = sourceFromEvent(event);
    if (!source) return;
    drag = {
      url: source.url,
      text: source.text,
      linkText: source.linkText,
      x: event.clientX,
      y: event.clientY,
      moved: false,
      pointer: event.pointerId,
      element: event.target,
      armedAt: Date.now(),
    };
  }, true);

  window.addEventListener('dragstart', function (event) {
    if (drag) {
      event.preventDefault();
      event.stopPropagation();
    }
  }, true);

  window.addEventListener('pointermove', function (event) {
    if (!drag) return;
    var dx = event.clientX - drag.x;
    var dy = event.clientY - drag.y;
    if (!drag.moved) {
      if (Math.abs(dx) < STEP && Math.abs(dy) < STEP) return;
      drag.moved = true;
      try {
        if (drag.element && drag.element.setPointerCapture) {
          drag.element.setPointerCapture(drag.pointer);
        }
      } catch (error) {}
      document.documentElement.style.userSelect = 'none';
      showBadge(drag.text ? '\uD83D\udd0d' : '\u2197');
    }
    if (badge) {
      badge.style.left = event.clientX + 14 + 'px';
      badge.style.top = event.clientY + 14 + 'px';
    }
  }, true);

  function finish(event) {
    if (!drag || !event.isTrusted) return;
    var item = drag;
    drag = null;
    hideBadge();
    document.documentElement.style.userSelect = '';
    try {
      if (item.element && item.element.releasePointerCapture) {
        item.element.releasePointerCapture(item.pointer);
      }
    } catch (error) {}
    if (!item.moved) return;
    var now = Date.now();
    if (now - lastAction < 400) return;
    lastAction = now;

    event.preventDefault();
    event.stopPropagation();

    var dx = event.clientX - item.x;
    var dy = event.clientY - item.y;
    var dir = Math.abs(dx) > Math.abs(dy) ? (dx > 0 ? 'R' : 'L') : dy > 0 ? 'D' : 'U';
    var action = MAP[dir] || 'none';
    if (action === 'none') return;

    var text = item.text;
    var url = item.url;
    var linkText = item.linkText || '';

    // Finding text is a search in this document, so it stays here. Everything else is the
    // backend's to do, and it is told which way the drag went, not what the page thinks that
    // means.
    if (action === 'find_next' || action === 'find_prev') {
      var needle = text || linkText;
      if (!needle) return;
      try {
        window.find(needle, false, action === 'find_prev', true, false, false, false);
      } catch (error) {}
      return;
    }
    report(dir, item);
  }

  window.addEventListener('pointerup', finish, true);

  window.addEventListener('mouseup', function (event) {
    if (!drag) return;
    finish(event);
  }, true);
  window.addEventListener('pointercancel', function () {
    drag = null;
    hideBadge();
    document.documentElement.style.userSelect = '';
  }, true);

  window.addEventListener('blur', function () {
    drag = null;
    hideBadge();
    document.documentElement.style.userSelect = '';
  });
})();

// Reading mode: the article, without the page around it.
//
// The extraction is a heuristic, and deliberately a small one: the block with the most
// text that is not navigation. A real reader scores every candidate against a model of
// what an article looks like; that is a library, and this is the part of one that matters
// for the pages a person actually reads - a news story, a blog post, a documentation
// page.
(function () {
  if (window.__mixReadable) return;
  window.__mixReadable = true;

  var NOISE = 'script,style,noscript,nav,header,footer,aside,form,iframe,button,svg';

  var score = function (element) {
    var text = (element.innerText || '').trim();
    if (text.length < 200) return 0;
    var links = element.querySelectorAll('a');
    var linkText = 0;
    for (var i = 0; i < links.length; i++) linkText += (links[i].innerText || '').length;
    // A block that is mostly links is a menu or a footer, not a story.
    var density = linkText / Math.max(1, text.length);
    if (density > 0.5) return 0;
    var paragraphs = element.querySelectorAll('p').length;
    return text.length * (1 - density) + paragraphs * 30;
  };

  var extract = function () {
    var candidates = document.querySelectorAll('article, main, [role=main], section, div');
    var best = null;
    var bestScore = 0;
    for (var i = 0; i < candidates.length; i++) {
      var value = score(candidates[i]);
      if (value > bestScore) {
        bestScore = value;
        best = candidates[i];
      }
    }
    if (!best) best = document.body;
    var clone = best.cloneNode(true);
    var junk = clone.querySelectorAll(NOISE);
    for (var j = junk.length - 1; j >= 0; j--) junk[j].remove();

    // Every image is resolved to an absolute address, because the document it lands in
    // has no base of its own.
    var images = clone.querySelectorAll('img');
    for (var k = 0; k < images.length; k++) {
      var src = images[k].currentSrc || images[k].src || '';
      if (src) images[k].setAttribute('src', src);
      else images[k].remove();
    }

    var title = document.querySelector('h1') || document.querySelector('title');
    return {
      title: (title && (title.innerText || title.textContent) || document.title || '').trim(),
      byline: (document.querySelector('meta[name=author]') || {}).content || '',
      html: clone.innerHTML.slice(0, 400000),
      url: location.href
    };
  };

  window.__mixExtractArticle = extract;
})();


// Browsing habits: the things a reader expects from a desktop browser and notices when they
// are missing. Each is off unless the settings say otherwise, because all three change what
// a click or a selection does on every page.
(function () {
  var cfg = window.__mixBrowsing || {};
  var tauri = window.__TAURI_INTERNALS__;
  if (!tauri || !tauri.invoke) return;

  var send = function (command, payload) {
    return tauri.invoke(command, payload);
  };

  // --- the bar revealed at the left edge ------------------------------------
  // The pointer touching the window's left edge brings the bookmarks bar out. Only the
  // crossing is reported, not every move: the wait and the hiding are the strip's business,
  // and a message per mousemove would be one ipc call per pixel.
  if (cfg.revealEdge > 0) {
    // `wasInside` starts false because the pointer starts outside the edge. Only a change of
    // that answer is worth a message.
    var wasInside = false;
    document.addEventListener("mousemove", function (event) {
      // Only the pointer really crossing brings the bar out; a page that fires its own
      // mousemove would be covering itself with the browser's own ui on request.
      if (!event.isTrusted) return;
      var inside = event.clientX <= Number(cfg.revealEdge);
      if (inside === wasInside) return;
      wasInside = inside;
      if (inside) {
        __mixSend("bar_reveal", { inside: true, delay: Number(cfg.revealDelay) || 0 }, "inside");
      } else {
        send("bar_reveal", { inside: false, delay: 0 }).catch(function () {});
      }
    }, { passive: true });
    // Leaving the window entirely is also leaving the edge.
    window.addEventListener("mouseout", function (event) {
      if (event.relatedTarget) return;
      if (!wasInside) return;
      wasInside = false;
      send("bar_reveal", { inside: false, delay: 0 }).catch(function () {});
    });
  }
  // --- where a link opens --------------------------------------------------
  // A page decides where a link goes: a new tab, a named window, the same tab. Two settings
  // override that decision, and they are the pair a reader turns on when a site insists on
  // opening everything in a tab they did not want. Only the two "new tab" answers are
  // intercepted; a link that would replace the page it is on already does what the current-tab
  // answer would ask for.
  if (cfg.forceCurrent || cfg.forceBackground) {
    var hijack = function (event) {
      if (event.defaultPrevented) return;
      if (event.button !== undefined && event.button !== 0) return;
      // A modified click is the reader asking for something specific.
      if (event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return;
      var anchor = event.target && event.target.closest ? event.target.closest("a[href]") : null;
      if (!anchor) return;
      var target = String(anchor.getAttribute("target") || "").toLowerCase();
      var href = anchor.href;
      if (!href || !/^https?:/i.test(href)) return;
      var opensElsewhere = target && target !== "_self" && target !== "_top" && target !== "_parent";
      if (!opensElsewhere) return;
      event.preventDefault();
      event.stopPropagation();
      if (cfg.forceCurrent) {
        location.href = href;
        return;
      }
      // `drag_action` is what a page is allowed to ask for: `tab_new` is reachable only
      // from the app's own pages, so a site could not call it even from here.
      send("drag_action", { kind: "open", url: href, background: true }).catch(function () {});
    };
    document.addEventListener("click", hijack, true);
    document.addEventListener("auxclick", hijack, true);
  }
  // --- copy on selection ---------------------------------------------------
  // A selection that has settled is copied without a keystroke. Debounced, because a drag
  // produces a selection in progress and copying each intermediate state would fill the
  // clipboard with prefixes of the sentence the reader meant to take.
  if (cfg.copyOnSelect) {
    var copyTimer = null;
    var lastCopied = "";
    document.addEventListener("selectionchange", function () {
      clearTimeout(copyTimer);
      copyTimer = setTimeout(function () {
        var text = String(window.getSelection ? window.getSelection() : "").trim();
        if (!text || text === lastCopied || text.length > 20000) return;
        // Never while the reader is typing: a selection inside an input is part of editing,
        // and replacing the clipboard there would fight the field's own copy and paste.
        var active = document.activeElement;
        if (active && /^(INPUT|TEXTAREA)$/.test(active.tagName)) return;
        lastCopied = text;
        send("clipboard_write", { text: text }).catch(function () {});
      }, 220);
    });
  }

  // --- autoscroll ----------------------------------------------------------
  // Hold the middle button and move: the page scrolls with the pointer, faster the further
  // it is from where the press happened. Released by the button coming up anywhere.
  if (cfg.autoscroll) {
    var state = null;
    var frame = null;

    var stop = function () {
      if (frame) cancelAnimationFrame(frame);
      frame = null;
      state = null;
    };

    var tick = function () {
      if (!state) return;
      // Distance from the anchor, squared off so small movements are gentle and large ones
      // move quickly - the shape every autoscroll has.
      var dx = state.x - state.anchorX;
      var dy = state.y - state.anchorY;
      var step = function (delta) {
        if (Math.abs(delta) < 2) return 0;
        var magnitude = Math.min(60, (Math.abs(delta) - 2) * 0.35);
        return delta < 0 ? -magnitude : magnitude;
      };
      window.scrollBy(step(dx), step(dy));
      frame = requestAnimationFrame(tick);
    };

    document.addEventListener("mousedown", function (event) {
      if (event.button !== 1) return;
      var target = event.target;
      // A field, a link and anything editable keep their own middle-click meaning.
      if (target && target.closest && target.closest("input, textarea, [contenteditable], a")) return;
      event.preventDefault();
      state = { anchorX: event.clientX, anchorY: event.clientY, x: event.clientX, y: event.clientY };
      frame = requestAnimationFrame(tick);
    }, true);

    document.addEventListener("mousemove", function (event) {
      if (!state) return;
      state.x = event.clientX;
      state.y = event.clientY;
    }, true);

    ["mouseup", "blur"].forEach(function (name) {
      window.addEventListener(name, stop, true);
    });
    document.addEventListener("keydown", function (event) {
      if (event.key === "Escape") stop();
    }, true);
  }
})();
