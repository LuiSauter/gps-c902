#!/usr/bin/env python3
"""Generates the road-following loops of the simulator `fleet` scenario.

Run once, by hand, from the repository root (Python standard library only):

    python3 -I crates/simulator/tools/gen-routes.py [--cache FILE] [--out FILE]

It sends ONE request to the public OSRM demo router (router.project-osrm.org) with every
loop's waypoints, splits the answer per loop, thins the road geometry (drops duplicates and
points within 2 m of a straight line, keeping corners), interpolates so that consecutive
points are at most 30 m apart, and writes `crates/simulator/src/santa_cruz_routes.rs`.
With `--cache FILE` the router answer is read from FILE when it exists (no network) and
saved there otherwise. Builds and tests never run this script and never use the network.

Map data (c) OpenStreetMap contributors, ODbL (https://www.openstreetmap.org/copyright).
"""

import argparse
import datetime
import json
import math
import os
import sys
import textwrap
import urllib.request

ROUTER = "https://router.project-osrm.org/route/v1/driving/"
USER_AGENT = "gps-c902-simulator-route-generator"
ATTRIBUTION = "© OpenStreetMap contributors, ODbL"
# Snapping: within this many metres of the waypoint, on a road heading within
# BEARING_RANGE degrees of the given direction of travel.
SNAP_RADIUS_M = 60
BEARING_RANGE = 45
SIMPLIFY_M = 2.0
MAX_STEP_M = 29.5
MIN_STEP_M = 0.5

# Loops: (name, description, waypoints). Each waypoint is (latitude, longitude, bearing of
# travel in degrees). Waypoints lie mid-block on the named streets, away from junctions;
# the loop returns to its first waypoint. Rings are driven clockwise, and the other loops
# clockwise on the map too, so that every turn between streets is a right turn (no
# U-turns at median openings).
LOOPS = [
    (
        "SEGUNDO_ANILLO",
        "2do anillo, full ring",
        [
            (-17.77061, -63.18223, 101),
            (-17.77108, -63.16915, 117),
            (-17.78651, -63.16451, 181),
            (-17.79587, -63.16662, 189),
            (-17.79824, -63.17647, 254),
            (-17.80084, -63.18886, 283),
            (-17.79034, -63.19439, 355),
            (-17.77423, -63.19183, 29),
        ],
    ),
    (
        "AV_BRASIL",
        "Av. Alemania out, 4to anillo south, back along Av. Brasil, 2do anillo",
        [
            (-17.76644, -63.16956, 20),
            (-17.76252, -63.15034, 150),
            (-17.77437, -63.14688, 181),
            (-17.78524, -63.16013, 243),
            (-17.78276, -63.16471, 356),
            (-17.77201, -63.16774, 318),
        ],
    ),
    (
        "CUARTO_ANILLO",
        "4to anillo, full ring",
        [
            (-17.74994, -63.18203, 85),
            (-17.75135, -63.16644, 100),
            (-17.75738, -63.15443, 135),
            (-17.78495, -63.14809, 184),
            (-17.80804, -63.15661, 230),
            (-17.82258, -63.18208, 268),
            (-17.81479, -63.20534, 311),
            (-17.78642, -63.21647, 0),
            (-17.76913, -63.20849, 42),
            (-17.75749, -63.20116, 25),
            (-17.75071, -63.18636, 47),
        ],
    ),
    (
        "ANILLOS_OESTE",
        "Av. Grigotá out, 4to anillo west and north, Av. Cristo Redentor in, 3er anillo back",
        [
            (-17.80594, -63.20139, 228),
            (-17.78642, -63.21647, 0),
            (-17.76913, -63.20849, 42),
            (-17.75749, -63.20116, 25),
            (-17.75071, -63.18636, 47),
            (-17.75808, -63.17857, 197),
            (-17.76072, -63.18646, 254),
            (-17.76454, -63.19858, 235),
            (-17.77788, -63.20525, 186),
            (-17.79564, -63.20547, 165),
        ],
    ),
    (
        "PRIMER_ANILLO",
        "1er anillo around the casco viejo",
        [
            (-17.77490, -63.18188, 78),
            (-17.77987, -63.17278, 172),
            (-17.78506, -63.17201, 171),
            (-17.79167, -63.17715, 258),
            (-17.78825, -63.18789, 339),
            (-17.78099, -63.18879, 1),
        ],
    ),
    (
        "EQUIPETROL",
        "Equipetrol: Av. San Martín, 3er anillo, Av. Cristo Redentor, 2do anillo",
        [
            (-17.76600, -63.19494, 329),
            (-17.76089, -63.19277, 58),
            (-17.76072, -63.18646, 74),
            (-17.76538, -63.18142, 200),
            (-17.77136, -63.18646, 253),
        ],
    ),
    (
        "NORTE",
        "North: Av. Cristo Redentor, 4to anillo, Av. Mutualista, 2do anillo",
        [
            (-17.76538, -63.18142, 20),
            (-17.75135, -63.16644, 100),
            (-17.76195, -63.15879, 213),
            (-17.77052, -63.17701, 269),
        ],
    ),
    (
        "SUR",
        "South: Av. Santos Dumont, 4to anillo, Av. Grigotá, 2do anillo",
        [
            (-17.80650, -63.18016, 181),
            (-17.82009, -63.19592, 293),
            (-17.80126, -63.19609, 47),
            (-17.80063, -63.18522, 71),
        ],
    ),
    (
        "OESTE",
        "West: Av. Roca y Coronado, 3er anillo, Av. San Martín, 2do anillo",
        [
            (-17.78524, -63.20426, 267),
            (-17.77788, -63.20525, 6),
            (-17.76454, -63.19858, 55),
            (-17.76600, -63.19494, 149),
        ],
    ),
]

EARTH_RADIUS_M = 6_371_000.0


def dist_m(a, b):
    lat1, lat2 = math.radians(a[0]), math.radians(b[0])
    dlat = lat2 - lat1
    dlon = math.radians(b[1] - a[1])
    h = math.sin(dlat / 2) ** 2 + math.cos(lat1) * math.cos(lat2) * math.sin(dlon / 2) ** 2
    return 2 * EARTH_RADIUS_M * math.asin(math.sqrt(h))


def local_xy(origin, p):
    k = 111_200.0
    return ((p[1] - origin[1]) * k * math.cos(math.radians(origin[0])), (p[0] - origin[0]) * k)


def offset_from_line_m(p, a, b):
    bx, by = local_xy(a, b)
    px, py = local_xy(a, p)
    len2 = bx * bx + by * by
    t = 0.0 if len2 == 0 else max(0.0, min(1.0, (px * bx + py * by) / len2))
    return math.hypot(px - t * bx, py - t * by)


def simplify(points, tolerance):
    """Douglas-Peucker on an open polyline (iterative); keeps both ends."""
    keep = [False] * len(points)
    keep[0] = keep[-1] = True
    stack = [(0, len(points) - 1)]
    while stack:
        i, j = stack.pop()
        worst, index = 0.0, None
        for k in range(i + 1, j):
            d = offset_from_line_m(points[k], points[i], points[j])
            if d > worst:
                worst, index = d, k
        if index is not None and worst > tolerance:
            keep[index] = True
            stack.extend([(i, index), (index, j)])
    return [p for p, k in zip(points, keep) if k]


def densify_closed(points, max_step):
    out = []
    for i, a in enumerate(points):
        b = points[(i + 1) % len(points)]
        n = max(1, math.ceil(dist_m(a, b) / max_step))
        for s in range(n):
            t = s / n
            out.append((a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t))
    return out


def bearing_deg(a, b):
    x, y = local_xy(a, b)
    return math.degrees(math.atan2(x, y)) % 360


def turn_deg(a, b, c):
    d = (bearing_deg(b, c) - bearing_deg(a, b)) % 360
    return min(d, 360 - d)


def fetch(cache):
    if cache and os.path.exists(cache):
        with open(cache, "rb") as f:
            return json.loads(f.read())
    waypoints = []
    for _, _, wps in LOOPS:
        waypoints.extend(wps + [wps[0]])
    coords = ";".join(f"{lon:.5f},{lat:.5f}" for lat, lon, _ in waypoints)
    bearings = ";".join(f"{b % 360},{BEARING_RANGE}" for _, _, b in waypoints)
    radiuses = ";".join(str(SNAP_RADIUS_M) for _ in waypoints)
    url = (
        f"{ROUTER}{coords}?overview=full&geometries=geojson&steps=true"
        f"&continue_straight=true&bearings={bearings}&radiuses={radiuses}"
    )
    req = urllib.request.Request(url, headers={"User-Agent": USER_AGENT})
    with urllib.request.urlopen(req, timeout=60) as resp:
        body = resp.read()
    if cache:
        with open(cache, "wb") as f:
            f.write(body)
    return json.loads(body)


def loop_legs(answer):
    """Yields (loop, legs of that loop), skipping the connector leg between loops."""
    legs = answer["routes"][0]["legs"]
    i = 0
    for loop in LOOPS:
        n = len(loop[2])
        yield loop, legs[i : i + n]
        i += n + 1


def process(legs):
    raw, streets, uturns = [], [], 0
    for leg in legs:
        for step in leg["steps"]:
            if step["maneuver"].get("modifier") == "uturn":
                uturns += 1
            name = step.get("name") or ""
            if streets and streets[-1][0] == name:
                streets[-1][1] += step["distance"]
            elif step["distance"] > 0:
                streets.append([name, step["distance"]])
            for lon, lat in step["geometry"]["coordinates"]:
                p = (lat, lon)
                if not raw or dist_m(raw[-1], p) >= MIN_STEP_M:
                    raw.append(p)
    while len(raw) > 1 and dist_m(raw[-1], raw[0]) < MIN_STEP_M:
        raw.pop()
    thin = simplify(raw + [raw[0]], SIMPLIFY_M)[:-1]
    points = [(round(la, 6), round(lo, 6)) for la, lo in densify_closed(thin, MAX_STEP_M)]
    dedup = []
    for p in points:
        if not dedup or dist_m(dedup[-1], p) >= MIN_STEP_M:
            dedup.append(p)
    if dist_m(dedup[-1], dedup[0]) < MIN_STEP_M:
        dedup.pop()
    return dedup, streets, uturns, len(raw), len(thin)


def check(name, points):
    n = len(points)
    steps = [dist_m(points[i], points[(i + 1) % n]) for i in range(n)]
    assert max(steps) <= 30.0 and min(steps) >= MIN_STEP_M, (name, min(steps), max(steps))
    reversals = sum(
        1
        for i in range(n)
        if turn_deg(points[i - 1], points[i], points[(i + 1) % n]) > 150
    )
    return sum(steps), reversals


def street_summary(streets):
    named = [(s or "(unnamed)", d) for s, d in streets if d >= 150]
    merged = []
    for s, d in named:
        if merged and merged[-1][0] == s:
            merged[-1][1] += d
        else:
            merged.append([s, d])
    return ", ".join(s for s, _ in merged)


def main():
    here = os.path.dirname(os.path.abspath(__file__))
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--cache", help="router answer cache file (outside the repository)")
    parser.add_argument(
        "--out", default=os.path.join(here, "..", "src", "santa_cruz_routes.rs")
    )
    args = parser.parse_args()
    answer = fetch(args.cache)
    if answer.get("code") != "Ok":
        sys.exit(f"router error: {answer.get('code')} {answer.get('message')}")

    blocks = []
    for (name, description, _), legs in loop_legs(answer):
        points, streets, uturns, n_raw, n_thin = process(legs)
        length, reversals = check(name, points)
        summary = street_summary(streets)
        print(
            f"{name}: {length / 1000:.2f} km, {len(points)} points "
            f"(raw {n_raw}, thinned {n_thin}), u-turns {uturns}, reversals {reversals}\n"
            f"    {summary}"
        )
        rows = []
        for i in range(0, len(points), 3):
            rows.append(
                "    " + " ".join(f"({la:.6f}, {lo:.6f})," for la, lo in points[i : i + 3])
            )
        doc = textwrap.wrap(
            f"{description} ({length / 1000:.1f} km, {len(points)} points). Streets: {summary}.",
            width=96,
        )
        blocks.append(
            "".join(f"/// {line}\n" for line in doc)
            + "#[rustfmt::skip]\n"
            + f"pub(crate) const {name}: &[(f64, f64)] = &[\n"
            + "\n".join(rows)
            + "\n];\n"
        )

    header = (
        "//! Road-following loops of the `fleet` scenario in Santa Cruz de la Sierra, Bolivia:\n"
        "//! closed loops of `(latitude, longitude)` points, at most 30 m apart, driven in order\n"
        "//! (the last point connects back to the first).\n"
        "//!\n"
        f"//! Map data {ATTRIBUTION} (https://www.openstreetmap.org/copyright).\n"
        "//! Generated by `crates/simulator/tools/gen-routes.py` from one request to the OSRM\n"
        f"//! demo router (router.project-osrm.org) on {datetime.date.today().isoformat()}."
        " Do not edit by hand.\n\n"
    )
    with open(args.out, "w", encoding="utf-8") as f:
        f.write(header + "\n".join(blocks))
    print(f"wrote {os.path.normpath(args.out)}")


if __name__ == "__main__":
    main()
