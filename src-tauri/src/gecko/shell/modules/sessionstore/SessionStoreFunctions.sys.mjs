// Stub for the session store hook the runtime asks for in its content processes. The host
// keeps no session store, so the two entry points do nothing.

export class SessionStoreFunctions {
  UpdateSessionStore() {}

  UpdateSessionStoreForStorage() {}
}

SessionStoreFunctions.prototype.QueryInterface = ChromeUtils.generateQI([
  "nsISessionStoreFunctions",
]);
