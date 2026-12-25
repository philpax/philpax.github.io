// Contents highlight: the last heading whose top has passed a line just below
// the sticky header.
function initScrollSpy() {
  const links = Array.from(document.querySelectorAll(".toc a[href^='#']"));
  if (!links.length) return;
  const headings = Array.from(
    new Set(links.map((link) => decodeURIComponent(link.hash.slice(1))))
  )
    .map((id) => document.getElementById(id))
    .filter(Boolean);
  const header = document.querySelector(".site > header");

  let frame = 0;
  function update() {
    frame = 0;
    const line =
      Math.max(0, header ? header.getBoundingClientRect().bottom : 0) + 48;
    let current = null;
    for (const heading of headings) {
      if (heading.getBoundingClientRect().top <= line) current = heading.id;
    }
    for (const link of links) {
      if (current && decodeURIComponent(link.hash.slice(1)) === current) {
        link.setAttribute("aria-current", "location");
      } else {
        link.removeAttribute("aria-current");
      }
    }
  }
  function schedule() {
    if (!frame) frame = requestAnimationFrame(update);
  }
  update();
  window.addEventListener("scroll", schedule, { passive: true });
  window.addEventListener("resize", schedule);
}

document.addEventListener("DOMContentLoaded", initScrollSpy);
