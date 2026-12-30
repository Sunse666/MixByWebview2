// Runs the injected video bar for real, on a page with a video on it.
//
// The bar is injected into every frame of every page, so whatever it does while nothing is
// happening is paid for everywhere. It used to watch the whole document for mutations and
// run its placement four times a second in each frame: a feed that keeps re-rendering itself
// made every frame do work for a video it did not have. This runs the block the way the page
// runs it and checks that nothing watches or polls, and that the bar still follows the video
// when the pointer moves, the page scrolls or resizes, the video reports a change, or the
// video changes size under a pointer that is not moving.
import { readFileSync } from "node:fs";
import vm from "node:vm";
import { El } from "./stub-el.mjs";

const source = readFileSync(new URL("../src-tauri/src/injected/forwarder.js", import.meta.url), "utf8");
const between = source
  .split("// A small player bar over the video the pointer is on.")[1]
  .split("// Keyboard control for the video the pointer is on.")[0];
const block = between && between.slice(between.indexOf("(function () {"));
if (!block || !block.trim().startsWith("(function () {") || !block.trim().endsWith("})();")) {
  throw new Error("forwarder.js no longer has the video bar block between its two headings");
}

const problems = [];
const expect = (what, got, want) => {
  if (JSON.stringify(got) !== JSON.stringify(want)) {
    problems.push(`${what}: expected ${JSON.stringify(want)}, got ${JSON.stringify(got)}`);
  }
};
process.on("unhandledRejection", (error) => {
  problems.push("unhandled rejection: " + String(error && error.stack ? error.stack : error).split("\n").slice(0, 3).join(" | "));
});

const video = (box) => ({
  tagName: "VIDEO",
  readyState: 4,
  ended: false,
  isConnected: true,
  playbackRate: 1,
  paused: true,
  muted: false,
  controls: false,
  box: { ...box },
  getBoundingClientRect() {
    const b = this.box;
    return { left: b.left, top: b.top, width: b.width, height: b.height, right: b.left + b.width, bottom: b.top + b.height };
  },
  style: {
    setProperty() {},
    getPropertyValue() { return ""; },
    getPropertyPriority() { return ""; },
    removeProperty() {},
  },
});

const listeners = {};
const windowListeners = {};
const frames = [];
const intervals = [];
const watchers = [];
const calls = [];
let mutations = 0;
let videos = [];

const document = {
  createElement: (tag) => new El(tag),
  querySelector: () => null,
  querySelectorAll: (selector) => (selector === "video" ? videos.slice() : []),
  addEventListener: (type, handler) => { (listeners[type] ||= []).push(handler); },
  body: new El("body"),
  documentElement: new El("html"),
  pictureInPictureEnabled: true,
  pictureInPictureElement: null,
  title: "A page with a video",
};

const sandbox = {
  __mixBrowsing: { pipButton: true, words: {} },
  __TAURI_INTERNALS__: {
    invoke: async (command, args) => {
      calls.push([command, args]);
      return null;
    },
  },
  document,
  HTMLVideoElement: { prototype: { requestPictureInPicture() {} } },
  ResizeObserver: class {
    constructor(callback) {
      this.callback = callback;
      this.targets = [];
      watchers.push(this);
    }
    observe(target) { this.targets.push(target); }
    unobserve(target) { this.targets = this.targets.filter((entry) => entry !== target); }
  },
  MutationObserver: class {
    constructor() { mutations += 1; }
    observe() {}
  },
  requestAnimationFrame: (run) => { frames.push(run); return frames.length; },
  setInterval: (run) => { intervals.push(run); return intervals.length; },
  setTimeout,
  clearTimeout,
  navigator: {},
  location: { protocol: "https:", origin: "https://site.test", hostname: "site.test", pathname: "/" },
  innerWidth: 1280,
  innerHeight: 720,
  addEventListener: (type, handler) => { (windowListeners[type] ||= []).push(handler); },
};
sandbox.window = sandbox;

const flush = () => {
  for (const run of frames.splice(0)) run(0);
};
const fire = (type, event = {}) => {
  for (const handler of (listeners[type] || []).slice()) handler(event);
};
const fireWindow = (type, event = {}) => {
  for (const handler of (windowListeners[type] || []).slice()) handler(event);
};
const bar = () => document.body.children.find((el) => el.id === "__mix-player");
const left = () => bar().style.left;
const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
/** The pointer somewhere on the page, away from the bar. */
const movePointer = () => fire("pointermove", { clientX: 12, clientY: 12 });

async function run() {
  videos = [video({ left: 100, top: 50, width: 640, height: 360 })];
  vm.runInNewContext(block, sandbox);

  expect("the bar watches nothing", mutations, 0);
  expect("and polls nothing", intervals.length, 0);

  flush();
  expect("the first placement puts the bar inside the video's top-right corner", left(), "602px");
  expect("at its top edge", bar().style.top, "60px");

  // Nothing is happening: the video has moved and time passes. The old bar re-placed itself
  // within a quarter of a second here.
  videos[0].box.left = 300;
  await wait(320);
  flush();
  expect("the bar does not follow a video nobody has touched", left(), "602px");

  videos[0].box.left = 100;
  movePointer();
  flush();
  expect("moving the pointer re-places it", left(), "602px");
  videos[0].box.left = 300;
  movePointer();
  flush();
  expect("and again, now that the video has moved", left(), "802px");

  videos[0].box.left = 100;
  fire("scroll");
  flush();
  expect("scrolling re-places it", left(), "602px");

  videos[0].box.left = 300;
  fireWindow("resize");
  flush();
  expect("resizing the window re-places it", left(), "802px");

  videos[0].box.left = 100;
  fire("play", { target: videos[0] });
  flush();
  expect("the video's own events re-place it", left(), "602px");

  videos[0].box.left = 300;
  fire("play", { target: { tagName: "DIV" } });
  flush();
  expect("a media event from something that is not a video does nothing", left(), "602px");

  expect("the video on screen is watched for its size", watchers.length === 1 && watchers[0].targets[0] === videos[0], true);
  videos[0].box.left = 100;
  watchers[0].callback();
  flush();
  expect("a video that changes size under a still pointer re-places the bar", left(), "602px");

  // A bigger video appears, as a page that swaps its player does.
  videos.push(video({ left: 0, top: 0, width: 1280, height: 720 }));
  movePointer();
  flush();
  expect("a bigger video takes the bar", left(), "1142px");
  expect("and the one watched for size follows it", watchers[0].targets.length === 1 && watchers[0].targets[0] === videos[1], true);

  videos.length = 0;
  movePointer();
  flush();
  expect("with no video the bar is hidden", bar().style.opacity, "0");
  expect("and nothing is watched", watchers[0].targets, []);
}

try {
  await run();
} catch (error) {
  problems.push("video bar threw: " + String(error && error.stack ? error.stack : error).split("\n").slice(0, 3).join(" | "));
}

if (problems.length) {
  for (const problem of problems) console.error("FAIL " + problem);
  process.exit(1);
}
// The bar's fade-out is still on its way; the gate carries on with the next check while it does.
console.log("ok   video bar: nothing watches or polls, and the bar follows the pointer, the scroll, the size and the video");
