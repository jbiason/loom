// Loom's maps, drawn with Leaflet on OpenStreetMap's tiles.
//
// There's a single map, in the `#map-viewer` popover, shared by every card:
// it's created the first time the popover opens, and reused after that.

/** The map in `#map-viewer`, once it's been opened. */
let loomMap = null;

/**
 * Opens `#map-viewer` with `name` below the map, and returns the map.
 *
 * The map is created only once the popover is shown: inside a hidden
 * element, it would measure 0x0 and load the wrong tiles. For the same
 * reason, a map that already exists is told its size may have changed.
 */
function openMapViewer(name) {
  const viewer = document.getElementById('map-viewer');
  viewer.querySelector('.name').textContent = name;
  viewer.showPopover();
  if (loomMap === null) {
    loomMap = L.map(viewer.querySelector('.map'));
    L.tileLayer('https://tile.openstreetmap.org/{z}/{x}/{y}.png', {
      maxZoom: 19,
      attribution:
        '&copy; <a href="https://www.openstreetmap.org/copyright">OpenStreetMap</a> contributors',
    }).addTo(loomMap);
  } else {
    loomMap.invalidateSize();
  }
  return loomMap;
}

/** Shows the whole world, with `name` below the map. */
function showMap(name) {
  openMapViewer(name).setView([20, 0], 2);
}
