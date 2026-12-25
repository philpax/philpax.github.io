// Music library. YouTube search links are generated here rather than in the
// page, where they would double its size. The liked filter needs script, so it
// starts hidden; ?likes=1 turns it on.
function initMusicLibrary() {
  const library = document.querySelector(".music-library");
  if (!library) return;

  function search(link, query) {
    link.href =
      "https://www.youtube.com/results?search_query=" +
      encodeURIComponent(query);
    link.target = "_blank";
    link.rel = "noopener noreferrer";
  }

  const albums = Array.from(library.querySelectorAll(".music-surface > section"));
  for (const album of albums) {
    const artist = album.querySelector(".album-heading .artist").textContent.trim();
    const albumLink = album.querySelector("a.album-link");
    search(albumLink, artist + " - " + albumLink.textContent.trim() + " album");
    for (const track of album.querySelectorAll("a.track")) {
      const trackArtist = track.querySelector(".artist");
      const name = track.querySelector(".name").textContent.trim();
      search(
        track,
        (trackArtist ? trackArtist.textContent.trim() : artist) + " - " + name
      );
    }
  }

  const checkbox = library.querySelector("#likes-filter-checkbox");
  checkbox.closest(".music-filter").hidden = false;
  const params = new URLSearchParams(window.location.search);
  checkbox.checked = params.get("likes") === "1";

  // Liked albums show in full; others show only their liked tracks.
  function apply() {
    const likes = checkbox.checked;
    for (const album of albums) {
      const liked = album.hasAttribute("data-starred");
      let any = false;
      for (const track of album.querySelectorAll("a.track")) {
        const visible = !likes || liked || track.hasAttribute("data-starred");
        track.style.display = visible ? "" : "none";
        any = any || visible;
      }
      album.style.display = !likes || liked || any ? "" : "none";
    }
  }

  checkbox.addEventListener("change", function () {
    apply();
    if (checkbox.checked) params.set("likes", "1");
    else params.delete("likes");
    const query = params.toString();
    history.replaceState(
      {},
      "",
      window.location.pathname + (query ? "?" + query : "") + window.location.hash
    );
  });
  if (checkbox.checked) apply();
}

document.addEventListener("DOMContentLoaded", initMusicLibrary);
