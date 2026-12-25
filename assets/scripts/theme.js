// Restores the chosen theme as a class on <html>. The page loads this script in
// its <head> and waits for it, so nothing has been drawn yet: with `defer` or
// `async`, the other theme would show first.
function restoreTheme() {
  const theme = storedChoice("theme");
  if (theme === "dark" || theme === "light") {
    document.documentElement.classList.add(theme);
  }
}
restoreTheme();

// Theme switch, added to the nav by script. Choosing a theme other than the
// system's pins it as a class on <html> and stores it; choosing the system's
// clears it. System changes don't override a pin.
// See https://verou.me/blog/2026/dark-mode-toggles/.
function createThemeSwitcher() {
  const list = document.querySelector(".site > header nav ul");
  if (!list) return;

  const darkQuery = window.matchMedia("(prefers-color-scheme: dark)");

  function effectiveTheme() {
    const root = document.documentElement.classList;
    if (root.contains("dark")) return "dark";
    if (root.contains("light")) return "light";
    return darkQuery.matches ? "dark" : "light";
  }

  function otherTheme(theme) {
    return theme === "dark" ? "light" : "dark";
  }

  function mark(icon) {
    const span = document.createElement("span");
    span.dataset.icon = icon;
    span.setAttribute("aria-hidden", "true");
    return span;
  }

  const button = document.createElement("button");
  button.type = "button";
  button.className = "theme-toggle";

  function render() {
    const current = effectiveTheme();
    const next = otherTheme(current);
    const label = "Switch to the " + next + " theme";
    button.setAttribute("aria-label", label);
    button.title = label;
    button.replaceChildren(mark(current), mark("arrow"), mark(next));
  }

  button.addEventListener("click", function () {
    const next = otherTheme(effectiveTheme());
    const system = darkQuery.matches ? "dark" : "light";
    const root = document.documentElement.classList;
    root.remove("dark", "light");
    if (next !== system) root.add(next);
    storeChoice("theme", next === system ? null : next);
    render();
  });

  // While the reader hasn't chosen, follow the system.
  darkQuery.addEventListener("change", render);

  render();
  const li = document.createElement("li");
  li.appendChild(button);
  list.appendChild(li);
}

document.addEventListener("DOMContentLoaded", createThemeSwitcher);
