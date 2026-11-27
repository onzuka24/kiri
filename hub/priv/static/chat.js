// The chat room's page (#165): the box empties once what was said is in
// the room (the server says "sent"), and keeps it when it was refused.
window.kiriHooks = Object.assign(window.kiriHooks || {}, {
  ChatBox: {
    mounted() {
      const input = this.el.querySelector("input[name=text]");
      this.handleEvent("sent", () => { input.value = ""; input.focus(); });
    },
  },
});
