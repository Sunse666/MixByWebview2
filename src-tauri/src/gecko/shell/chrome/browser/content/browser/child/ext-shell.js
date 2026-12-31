// The child side of the tabs API (tabs.connect and tabs.sendMessage) is a browser module
// that Firefox registers from child/ext-browser.js. The host registers only the part it
// ships; the menus and omnibox child modules join when their parent modules do.

"use strict";

extensions.registerModules({
  tabs: {
    url: "chrome://browser/content/child/ext-tabs.js",
    scopes: ["addon_child"],
    paths: [["tabs"]],
  },
});
