// Copy button on every code block. The block scrolls sideways, so it is
// wrapped and the button sits on the wrapper.
function initCodeCopyButtons() {
  // Sized in markup too, so the icon is sane without the stylesheet.
  function icon(path) {
    return (
      '<svg aria-hidden="true" width="1em" height="1em" viewBox="0 0 256 256"><path d="' +
      path +
      '"/></svg>'
    );
  }
  const COPY_ICON = icon(
    "M216 32H88a8 8 0 0 0-8 8v40H40a8 8 0 0 0-8 8v128a8 8 0 0 0 8 8h128a8 8 0 0 0 8-8v-40h40a8 8 0 0 0 8-8V40a8 8 0 0 0-8-8ZM160 208H48V96h112Zm48-48h-32V88a8 8 0 0 0-8-8H96V48h112Z"
  );
  const COPIED_ICON = icon(
    "m229.66 77.66-128 128a8 8 0 0 1-11.32 0l-56-56a8 8 0 0 1 11.32-11.32L96 188.69 218.34 66.34a8 8 0 0 1 11.32 11.32Z"
  );

  document.querySelectorAll(".prose pre").forEach(function (block) {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "code-copy";
    button.innerHTML = COPY_ICON;
    button.setAttribute("aria-label", "Copy code");
    button.addEventListener("click", function () {
      const code = block.querySelector("code");
      if (!code) return;
      navigator.clipboard.writeText(code.textContent.trim()).then(
        function () {
          button.innerHTML = COPIED_ICON;
          button.setAttribute("aria-label", "Code copied");
          setTimeout(function () {
            button.innerHTML = COPY_ICON;
            button.setAttribute("aria-label", "Copy code");
          }, 2000);
        },
        function () {
          button.textContent = "copy failed";
        }
      );
    });
    const wrapper = document.createElement("div");
    wrapper.className = "code-block";
    block.replaceWith(wrapper);
    wrapper.append(block, button);
  });
}

document.addEventListener("DOMContentLoaded", initCodeCopyButtons);
