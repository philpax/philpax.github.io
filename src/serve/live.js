// Reloads the page once the server has a newer version of it, and shows what is wrong with the
// site.
(() => {
  const { version } = document.currentScript.dataset;
  let boot = null;
  let panel = null;

  const show = ({ here, elsewhere }) => {
    const wasOpen = panel?.shadowRoot.querySelector("details").open ?? true;
    panel?.remove();
    panel = null;
    if (here.length === 0 && elsewhere === 0) return;

    const count = (n, where) => `${n} ${n === 1 ? "error" : "errors"} ${where}`;
    const summary = document.createElement("summary");
    summary.textContent = [
      here.length > 0 && count(here.length, "here"),
      elsewhere > 0 && count(elsewhere, "in other documents"),
    ]
      .filter(Boolean)
      .join(", ");
    const list = document.createElement("pre");
    list.textContent = here.join("\n");
    const details = document.createElement("details");
    details.open = wasOpen;
    details.append(summary, ...(here.length > 0 ? [list] : []));

    // Apart from the page's own styles, in both directions.
    panel = document.createElement("div");
    const style = document.createElement("style");
    style.textContent = `
      :host { all: initial; }
      details {
        position: fixed; inset: auto 0 0 0; z-index: 2147483647;
        max-height: 50vh; overflow: auto; box-sizing: border-box; padding: 0.75em 1em;
        background: #300; color: #fff; border-top: 3px solid #f55;
        font: 14px/1.5 ui-monospace, monospace;
      }
      summary { cursor: pointer; font-weight: bold; }
      pre { margin: 0.5em 0 0; font: inherit; white-space: pre-wrap; overflow-wrap: anywhere; }
      @media print { details { display: none; } }
    `;
    panel.attachShadow({ mode: "open" }).append(style, details);
    document.body.append(panel);
  };

  const listen = ({ data }) => {
    const news = JSON.parse(data);
    if (news.type === "boot") {
      const isAnother = boot !== null && boot !== news.id;
      boot = news.id;
      if (isAnother) location.reload();
      // Errors are only told once there are any.
      show({ here: [], elsewhere: 0 });
    } else if (news.type === "reload") {
      location.reload();
    } else if (news.type === "errors") {
      show(news);
    }
  };

  const connect = () => {
    const protocol = location.protocol === "https:" ? "wss:" : "ws:";
    const socket = new WebSocket(`${protocol}//${location.host}/__live`);
    socket.onopen = () =>
      socket.send(JSON.stringify({ path: location.pathname, version }));
    socket.onmessage = listen;
    // Also when the server stops, which may be back soon.
    socket.onclose = () => setTimeout(connect, 500);
  };
  connect();
})();
