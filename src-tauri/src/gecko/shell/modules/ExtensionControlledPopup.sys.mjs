// Stub for the notification that asks whether an extension may hide tabs. The host has no
// tab strip to show it on, so it never opens.

export class ExtensionControlledPopup {
  constructor(options) {
    this.options = options;
  }

  open() {}

  clearConfirmation() {}
}
