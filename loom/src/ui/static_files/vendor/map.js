// Loom's maps, drawn with Leaflet on OpenStreetMap's tiles.
//
// There's a single map, in the `#map-viewer` popover, shared by every card:
// it's created the first time the popover opens, and reused after that.
// Whatever it showed before (a track, a message) is cleared each time it
// opens.

/** The map in `#map-viewer`, once it's been opened. */
let loomMap = null;
/** What's drawn on the map: lines, points and areas, or a knot's spot. */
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
 * Shows the spot at `latitude` and `longitude` (a knot's location) as a
 * circle, close up, with `name` below the map.
 */
function showLocation(latitude, longitude, name) {
  const map = openMapViewer(name);
  L.circleMarker([latitude, longitude], { radius: 8 }).addTo(loomMapLayers);
  map.setView([latitude, longitude], 16);
}

/**
 * Shows the GPX or KML file at `url`, with `name` below the map, zoomed to
 * fit everything drawn. Which one it is comes from the file's content, not
 * its name.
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

  const file = new DOMParser().parseFromString(text, 'application/xml');
  const root = file.querySelector('parsererror') === null ? file.documentElement.localName : null;
  if (root === 'gpx') {
    drawGpx(file);
  } else if (root === 'kml') {
    drawKml(file);
  } else {
    showMapMessage("This bead isn't a GPX or KML file.");
    return;
  }

  if (loomMapLayers.getLayers().length === 0) {
    showMapMessage('This bead has no points to draw.');
    return;
  }
  showMapMessage(null);
  map.fitBounds(loomMapLayers.getBounds(), { padding: [24, 24], maxZoom: 17 });
}

// Both formats' elements are in namespaces (GPX's changed between versions,
// and KML mixes in Google's `gx:` one), so they're found by their local
// name, in any namespace, anywhere inside `parent`.
function elementsNamed(parent, name) {
  return Array.from(parent.getElementsByTagNameNS('*', name));
}

/** Whether `[lat, lon]` are both numbers. */
function validPoint([lat, lon]) {
  return Number.isFinite(lat) && Number.isFinite(lon);
}

/** Draws the valid points of `latLngs` as a line, if there are any. */
function drawLine(latLngs) {
  const valid = latLngs.filter(validPoint);
  if (valid.length > 0) {
    L.polyline(valid, { weight: 4 }).addTo(loomMapLayers);
  }
}

/** Draws `latLng` as a circle, if it's valid. */
function drawPoint(latLng) {
  if (validPoint(latLng)) {
    L.circleMarker(latLng, { radius: 6 }).addTo(loomMapLayers);
  }
}

/**
 * Draws a GPX file: its tracks and routes as lines, its waypoints as
 * circles.
 */
function drawGpx(gpx) {
  const point = (element) => [
    Number.parseFloat(element.getAttribute('lat')),
    Number.parseFloat(element.getAttribute('lon')),
  ];

  // A track can have several segments (a recording paused and resumed), each
  // its own line; a route is a single line.
  for (const segment of elementsNamed(gpx, 'trkseg')) {
    drawLine(elementsNamed(segment, 'trkpt').map(point));
  }
  for (const route of elementsNamed(gpx, 'rte')) {
    drawLine(elementsNamed(route, 'rtept').map(point));
  }
  for (const waypoint of elementsNamed(gpx, 'wpt')) {
    drawPoint(point(waypoint));
  }
}

/**
 * Draws a KML file: its points as circles, its lines and Google's recorded
 * tracks (`gx:Track`) as lines, and its polygons as lightly filled areas,
 * holes included. Shapes grouped in a `MultiGeometry` are found like any
 * other. KML's own styles (colors, icons) are ignored.
 */
function drawKml(kml) {
  // KML's coordinates are longitude first: `<coordinates>` holds
  // "lon,lat[,alt]" tuples separated by spaces, and `gx:coord` a single
  // "lon lat alt".
  const tuples = (element) => {
    const coordinates = elementsNamed(element, 'coordinates')[0];
    return (coordinates?.textContent ?? '')
      .trim()
      .split(/\s+/)
      .filter((tuple) => tuple !== '')
      .map((tuple) => {
        const [lon, lat] = tuple.split(',').map(Number.parseFloat);
        return [lat, lon];
      });
  };

  for (const point of elementsNamed(kml, 'Point')) {
    const [first] = tuples(point);
    if (first !== undefined) {
      drawPoint(first);
    }
  }
  for (const line of elementsNamed(kml, 'LineString')) {
    drawLine(tuples(line));
  }
  for (const track of elementsNamed(kml, 'Track')) {
    drawLine(
      elementsNamed(track, 'coord').map((coord) => {
        const [lon, lat] = coord.textContent.trim().split(/\s+/).map(Number.parseFloat);
        return [lat, lon];
      }),
    );
  }
  // A polygon's outer ring, then its holes (inner rings), each a closed list
  // of points.
  for (const polygon of elementsNamed(kml, 'Polygon')) {
    const rings = ['outerBoundaryIs', 'innerBoundaryIs']
      .flatMap((boundary) => elementsNamed(polygon, boundary))
      .map((boundary) => tuples(boundary).filter(validPoint))
      .filter((ring) => ring.length > 0);
    if (rings.length > 0) {
      L.polygon(rings, { weight: 2, fillOpacity: 0.15 }).addTo(loomMapLayers);
    }
  }
}
