// Reloads the page once the server has a newer version of it.
(() => {
  const { version } = document.currentScript.dataset;
  let boot = null;

  const listen = ({ data }) => {
    const news = JSON.parse(data);
    if (news.type === "boot") {
      const isAnother = boot !== null && boot !== news.id;
      boot = news.id;
      if (isAnother) location.reload();
    } else if (news.type === "reload") {
      location.reload();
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
