// The notes rail: the filter, the notes' ages, and the current row in view.
function initNotesRail() {
  const rail = document.querySelector(".notes-rail");
  if (!rail) return;
  initRailFilter(rail);
  initNoteAges(rail);
  initRailHide();

  // On a deep link the current row may be far down the tree; scroll the tree
  // (not the page) to it.
  const tree = rail.querySelector(".rail-tree > .notes-level");
  const row = rail.querySelector(".rail-row[aria-current]");
  if (row && tree.scrollHeight > tree.clientHeight) {
    const treeBox = tree.getBoundingClientRect();
    const rowBox = row.getBoundingClientRect();
    if (rowBox.bottom > treeBox.bottom) {
      tree.scrollTop += rowBox.bottom - treeBox.bottom;
    } else if (rowBox.top < treeBox.top) {
      tree.scrollTop -= treeBox.top - rowBox.top;
    }
  }
}

// Restores whether the reader hid the notes rail. A note calls this between the
// checkbox and the rail, so that the rail is never drawn first.
function restoreRail() {
  document.getElementById("rail-hide").checked = storedChoice("rail") === "hidden";
}

// Remembers whether the reader hid the rail, so the next note opens the same
// way.
function initRailHide() {
  const box = document.getElementById("rail-hide");
  box.addEventListener("change", function () {
    storeChoice("rail", box.checked ? "hidden" : null);
  });
}

// Keeps matching rows, their descendants and their ancestor folders, opening
// kept folders. Clearing restores the previous checkbox state.
function initRailFilter(rail) {
  const input = rail.querySelector(".rail-search");
  const tree = rail.querySelector(".rail-tree > .notes-level");
  input.closest("label").hidden = false;

  const boxes = Array.from(rail.querySelectorAll(".rail-branch"));
  const empty = rail.querySelector(".rail-empty");
  let saved = null;

  function filter(level, needle, keepAll) {
    let any = false;
    for (const item of level.children) {
      const label = item.querySelector(":scope > .rail-row-wrap .rail-row-label");
      const match = keepAll || label.textContent.toLowerCase().includes(needle);
      const children = item.querySelector(":scope > .notes-level");
      const childMatch = children ? filter(children, needle, match) : false;
      const visible = match || childMatch;
      item.hidden = !visible;
      const box = item.querySelector(":scope > .rail-branch");
      if (box && visible) box.checked = true;
      any = any || visible;
    }
    return any;
  }

  function showAll(level) {
    for (const item of level.querySelectorAll("li")) item.hidden = false;
  }

  input.addEventListener("input", function () {
    const needle = input.value.trim().toLowerCase();
    if (!needle) {
      showAll(tree);
      empty.hidden = true;
      if (saved) {
        boxes.forEach((box, i) => (box.checked = saved[i]));
        saved = null;
      }
      return;
    }
    if (!saved) saved = boxes.map((box) => box.checked);
    empty.hidden = filter(tree, needle, false);
  });
}

// A note's age as "5d", "6 wk", "4 mo" or "2 yr".
function initNoteAges(rail) {
  const DAY = 86400000;
  const now = Date.now();
  function age(days) {
    if (days === 0) return "today";
    if (days < 14) return days + "d";
    if (days < 60) return Math.round(days / 7) + " wk";
    if (days < 365) return Math.round(days / 30.4) + " mo";
    return Math.round(days / 365.25) + " yr";
  }
  rail.querySelectorAll("time.rail-age[datetime]").forEach(function (time) {
    const at = Date.parse(time.getAttribute("datetime"));
    if (Number.isNaN(at)) return;
    time.textContent = age(Math.max(0, Math.round((now - at) / DAY)));
  });
}

document.addEventListener("DOMContentLoaded", initNotesRail);
