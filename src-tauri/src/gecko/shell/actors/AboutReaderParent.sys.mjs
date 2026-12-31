// Stub for the reader mode actor that the desktop extension glue listens on. The host has no
// reader mode, so nothing is ever dispatched.

export class AboutReaderParent {
  static addMessageListener() {}

  static removeMessageListener() {}
}
