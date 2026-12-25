// The reader's choices, kept between pages. Storage may be unavailable; a choice
// then lasts the page.
function storedChoice(name) {
  try {
    return localStorage.getItem(name);
  } catch (e) {
    return null;
  }
}
function storeChoice(name, value) {
  try {
    if (value === null) localStorage.removeItem(name);
    else localStorage.setItem(name, value);
  } catch (e) {
    // See above.
  }
}
