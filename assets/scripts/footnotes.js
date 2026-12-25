// Footnotes. Without script the marker opens its note via :target; this
// upgrades it to an in-place disclosure. When notes sit in the margin there is
// nothing to open, so the marker is removed from the tab order and a11y tree.
function initFootnotes() {
  document.addEventListener("click", function (event) {
    const mark = event.target.closest(".prose .fn-mark");
    if (!mark) return;
    event.preventDefault();
    if (mark.closest("[data-sidenotes-active]")) return;
    // The note is the marker's next sibling, so CSS opens it from aria-expanded.
    const open = mark.getAttribute("aria-expanded") === "true";
    mark.setAttribute("aria-expanded", open ? "false" : "true");
  });

  // Each prose takes its own markers, not those of a prose nested in it (an
  // embed's caption), whose column differs.
  document.querySelectorAll(".prose").forEach(function (host) {
    const marks = Array.from(host.querySelectorAll(".fn-mark")).filter(function (mark) {
      return mark.closest(".prose") === host;
    });
    if (!marks.length) return;
    const note = marks[0].nextElementSibling;
    function sync() {
      const asSidenote = getComputedStyle(note).float === "right";
      host.toggleAttribute("data-sidenotes-active", asSidenote);
      marks.forEach(function (mark) {
        if (asSidenote) {
          mark.setAttribute("tabindex", "-1");
          mark.setAttribute("aria-hidden", "true");
          mark.removeAttribute("aria-expanded");
        } else {
          mark.removeAttribute("tabindex");
          mark.removeAttribute("aria-hidden");
          if (!mark.hasAttribute("aria-expanded")) {
            mark.setAttribute("aria-expanded", "false");
          }
        }
      });
    }
    sync();
    // Margin fit depends on the prose's width: its column, measure and gutter.
    new ResizeObserver(sync).observe(host);
  });
}

document.addEventListener("DOMContentLoaded", initFootnotes);
