// Loom's maps, drawn with Leaflet on OpenStreetMap's tiles.
//
// There's a single map, in the `#map-viewer` popover, shared by every card:
// it's created the first time the popover opens, and reused after that.
// Whatever it showed before (a track, a message) is cleared each time it
// opens.

/** The map in `#map-viewer`, once it's been opened. */
let loomMap = null;
/** What's drawn on the map: tracks, routes and waypoints. */
let loomMapLayers = null;
/**
 * Counts the times the map was opened, so a file that finishes loading after
 * another one was opened isn't drawn over it.
 */
let loomMapOpened = 0;

/**
 * Opens `#map-viewer` with `name` below the map, clears it, and returns the
 * map.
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
    loomMapLayers = L.featureGroup().addTo(loomMap);
  } else {
    loomMap.invalidateSize();
    loomMapLayers.clearLayers();
  }
  showMapMessage(null);
  loomMapOpened += 1;
  return loomMap;
}

/** Shows `text` over the map, or hides the message if it's `null`. */
function showMapMessage(text) {
  const message = document.querySelector('#map-viewer .map-message');
  message.textContent = text ?? '';
  message.hidden = text === null;
}

/** Shows the whole world, with `name` below the map. */
function showMap(name) {
  openMapViewer(name).setView([20, 0], 2);
}

/**
 * Shows the GPX file at `url`, with `name` below the map: its tracks and
 * routes as lines, its waypoints as circles, zoomed to fit them all.
 */
async function showTrack(url, name) {
  const map = openMapViewer(name);
  const opened = loomMapOpened;
  map.setView([20, 0], 2);
  showMapMessage('Loading...');

  let text;
  try {
    const response = await fetch(url);
    if (!response.ok) {
      throw new Error(`${response.status} ${response.statusText}`);
    }
    text = await response.text();
  } catch (error) {
    if (opened === loomMapOpened) {
      showMapMessage("Couldn't load this bead.");
    }
    console.error(`Couldn't load ${url}:`, error);
    return;
  }
  if (opened !== loomMapOpened) {
    return;
  }

  const gpx = new DOMParser().parseFromString(text, 'application/xml');
  if (gpx.querySelector('parsererror') !== null || gpx.documentElement.localName !== 'gpx') {
    showMapMessage("This bead isn't a GPX file.");
    return;
  }

  // GPX elements are in a namespace (which changed between versions), so
  // they're found by their local name, in any namespace.
  const elements = (parent, name) => Array.from(parent.getElementsByTagNameNS('*', name));
  const point = (element) => [
    Number.parseFloat(element.getAttribute('lat')),
    Number.parseFloat(element.getAttribute('lon')),
  ];
  const valid = ([lat, lon]) => Number.isFinite(lat) && Number.isFinite(lon);
  const line = (points) => {
    const latLngs = points.map(point).filter(valid);
    if (latLngs.length > 0) {
      L.polyline(latLngs, { weight: 4 }).addTo(loomMapLayers);
    }
  };

  // A track can have several segments (a recording paused and resumed), each
  // its own line; a route is a single line.
  for (const segment of elements(gpx, 'trkseg')) {
    line(elements(segment, 'trkpt'));
  }
  for (const route of elements(gpx, 'rte')) {
    line(elements(route, 'rtept'));
  }
  for (const waypoint of elements(gpx, 'wpt').map(point).filter(valid)) {
    L.circleMarker(waypoint, { radius: 6 }).addTo(loomMapLayers);
  }

  if (loomMapLayers.getLayers().length === 0) {
    showMapMessage('This bead has no points to draw.');
    return;
  }
  showMapMessage(null);
  map.fitBounds(loomMapLayers.getBounds(), { padding: [24, 24], maxZoom: 17 });
}
