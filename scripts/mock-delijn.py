#!/usr/bin/env python3
"""A small stand-in for De Lijn's Open Data API (Core, Search and GTFS Realtime), for trying LijnCtrl
on a device without a real API key:

    python3 mock-delijn.py 8080        # then start LijnCtrl with LIJNCTRL_TEST_BASE=http://127.0.0.1:8080

It answers in De Lijn's own format (Dutch field names, swapped coordinates in the Search API, numbers
as strings or numbers) for a made-up network of three lines in Gent, with departures that follow the
clock, live predictions, a cancelled trip, disruptions, a diversion and live vehicles. The API key is
"test-key-123"; any other key gets De Lijn's 401 answer.
"""
import json, math, sys, datetime
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlparse, parse_qs, unquote
from zoneinfo import ZoneInfo

TZ = ZoneInfo("Europe/Brussels")
KEY = "test-key-123"
GTFS_KEY = "test-gtfs-456"

STOPS = {
    "200105": ("Gent Flanders Expo", "Gent", 51.0240, 3.6930),
    "200101": ("Gent Sint-Pietersstation", "Gent", 51.0365, 3.7106),
    "200553": ("Gent Korenmarkt perron 1", "Gent", 51.0545, 3.7213),
    "200554": ("Gent Korenmarkt perron 2", "Gent", 51.0547, 3.7218),
    "200103": ("Gent Gravensteen", "Gent", 51.0571, 3.7208),
    "200104": ("Gent Rabot", "Gent", 51.0623, 3.7164),
    "200106": ("Evergem Brielken", "Evergem", 51.0950, 3.7090),
    "200107": ("Gent UZ", "Gent", 51.0230, 3.7240),
    "200102": ("Gent Zuid", "Gent", 51.0480, 3.7300),
    "200108": ("Gent Moscou", "Gent", 51.0330, 3.7520),
    "200109": ("Zwijnaarde Dorp", "Zwijnaarde", 51.0010, 3.7120),
    "200110": ("Oostakker Dorp", "Oostakker", 51.0830, 3.7650),
}
# line: (public, type, description, colour codes (fg, bg, border), headway minutes, {direction: [stops]})
LINES = {
    "1": ("1", "TRAM", "Flanders Expo - Korenmarkt - Evergem Brielken", ("ZW", "GE", "GE"), 10,
          {"HEEN": ["200105", "200101", "200553", "200103", "200104", "200106"],
           "TERUG": ["200106", "200104", "200103", "200554", "200101", "200105"]}),
    "4": ("4", "TRAM", "UZ - Korenmarkt - Moscou", ("WI", "GR", "GR"), 12,
          {"HEEN": ["200107", "200101", "200553", "200102", "200108"],
           "TERUG": ["200108", "200102", "200554", "200101", "200107"]}),
    "70": ("70", "BUS", "Zwijnaarde - Korenmarkt - Oostakker", ("WI", "BL", "BL"), 15,
           {"HEEN": ["200109", "200102", "200554", "200103", "200110"],
            "TERUG": ["200110", "200103", "200553", "200102", "200109"]}),
}
COLOURS = {"GE": "#FFCC11", "ZW": "#000000", "WI": "#FFFFFF", "GR": "#2E9E46", "BL": "#1C5FAE"}
ENTITY = "2"
HOP = 3  # minutes between stops


def now():
    return datetime.datetime.now(TZ)


def iso(t):
    return t.astimezone(TZ).strftime("%Y-%m-%dT%H:%M:%S")


def stop_json(n, swapped=False):
    name, town, lat, lon = STOPS[n]
    c = {"latitude": lon, "longitude": lat} if swapped else {"latitude": lat, "longitude": lon}
    return {"entiteitnummer": ENTITY, "haltenummer": int(n), "omschrijving": name, "omschrijvingLang": name,
            "omschrijvingGemeente": town, "geoCoordinaat": c, "halteToegankelijkheden": ["ROLSTOEL"] if n == "200553" else []}


def trips_of(line, direction, day):
    """(trip number, start datetime) for every run of a line direction on a service day."""
    headway = LINES[line][4]
    base = datetime.datetime(day.year, day.month, day.day, 5, 0, tzinfo=TZ)
    offset = 0 if direction == "HEEN" else headway // 2
    out = []
    t = base + datetime.timedelta(minutes=offset)
    i = 0
    while t.hour >= 5 or t.day == day.day:
        if t > base + datetime.timedelta(hours=19, minutes=30):
            break
        out.append((f"{int(line):02d}{0 if direction == 'HEEN' else 1}{i:03d}", t))
        t += datetime.timedelta(minutes=headway)
        i += 1
    return out


def delay(trip):
    return [0, 1, 2, -1, 4, 0, 1][int(trip) % 7]


def cancelled(trip):
    return int(trip) % 23 == 5


def passages(line, direction, trip, start, day, live, only=None):
    stops = LINES[line][5][direction]
    dest = STOPS[stops[-1]][0]
    out = []
    n = now()
    for i, s in enumerate(stops):
        if only and s != only:
            continue
        sched = start + datetime.timedelta(minutes=HOP * i)
        p = {"doorkomstId": f"{day.isoformat()}_{line}_{direction}_{trip}_{s}", "entiteitnummer": ENTITY,
             "lijnnummer": int(line), "richting": direction, "ritnummer": trip, "bestemming": dest,
             "plaatsBestemming": STOPS[stops[-1]][1], "vias": [STOPS[stops[len(stops) // 2]][0]] if len(stops) > 4 else [],
             "haltenummer": s, "dienstregelingTijdstip": iso(sched)}
        if live:
            statuses = []
            on_road = start - datetime.timedelta(minutes=30) <= n <= start + datetime.timedelta(minutes=HOP * len(stops) + 5)
            if cancelled(trip):
                statuses = ["GESCHRAPT"]
            elif on_road:
                p["real-timeTijdstip"] = iso(sched + datetime.timedelta(minutes=delay(trip)))
                statuses = ["REALTIME"]
            if sched + datetime.timedelta(minutes=delay(trip) + 1) < n and not cancelled(trip):
                statuses.append("VERSTREKEN")
            p["predictionStatussen"] = statuses
        out.append(p)
    return out


def departures_at(stop, day, live, window=None):
    out = []
    n = now()
    for line, info in LINES.items():
        for direction, stops in info[5].items():
            if stop not in stops or stop == stops[-1]:
                continue
            for trip, start in trips_of(line, direction, day):
                ps = passages(line, direction, trip, start, day, live, only=stop)
                for p in ps:
                    t = datetime.datetime.fromisoformat(p["dienstregelingTijdstip"]).replace(tzinfo=TZ)
                    if window and not (n - datetime.timedelta(minutes=2) <= t <= n + datetime.timedelta(minutes=window)):
                        continue
                    out.append(p)
    out.sort(key=lambda p: p["dienstregelingTijdstip"])
    return out


def disruptions_stop(stop):
    if stop == "200553":
        return [{"titel": "Werken aan de Korenmarkt", "omschrijving": "Tram 4 stopt aan een tijdelijke halte 50 m verder.",
                 "titelMeertalig": {"nederlands": "Werken aan de Korenmarkt", "engels": "Works at Korenmarkt", "frans": "Travaux au Korenmarkt", "duits": "Bauarbeiten am Korenmarkt"},
                 "omschrijvingMeertalig": {"nederlands": "Tram 4 stopt aan een tijdelijke halte 50 m verder.", "engels": "Tram 4 stops at a temporary stop 50 m further on.", "frans": "Le tram 4 s'arrête à un arrêt provisoire 50 m plus loin.", "duits": "Die Tram 4 hält an einer provisorischen Haltestelle 50 m weiter."},
                 "periode": {"startDatum": (now() - datetime.timedelta(days=2)).strftime("%Y-%m-%dT06:00:00"), "eindDatum": (now() + datetime.timedelta(days=5)).strftime("%Y-%m-%dT20:00:00")},
                 "lijnrichtingen": [{"entiteitnummer": ENTITY, "lijnnummer": 4, "richting": "HEEN", "omschrijving": LINES["4"][2]}]}]
    return []


def diversions_line(line, direction):
    if line == "70" and direction == "TERUG":
        return [{"titel": "Omleiding Oostakker", "omschrijving": "Lijn 70 rijdt om via de Antwerpsesteenweg.",
                 "titelMeertalig": {"engels": "Diversion in Oostakker"}, "omschrijvingMeertalig": {"engels": "Line 70 is diverted via Antwerpsesteenweg."},
                 "periode": {"startDatum": now().strftime("%Y-%m-%d"), "eindDatum": None},
                 "lijnrichtingen": [{"entiteitnummer": ENTITY, "lijnnummer": "70", "richting": "TERUG"}], "referentieOmleiding": "X1"}]
    return []


def gtfs_feed(vehicle_filter=None):
    n = now()
    entities = []
    day = n.date()
    for line, info in LINES.items():
        for direction, stops in info[5].items():
            for trip, start in trips_of(line, direction, day):
                if cancelled(trip):
                    continue
                d = delay(trip)
                begin = start + datetime.timedelta(minutes=d)
                end = begin + datetime.timedelta(minutes=HOP * (len(stops) - 1))
                if not (begin - datetime.timedelta(minutes=2) <= n <= end):
                    continue
                pos = max(0.0, (n - begin).total_seconds() / 60 / HOP)
                i = min(int(pos), len(stops) - 2)
                f = min(1.0, pos - i)
                a, b = STOPS[stops[i]], STOPS[stops[i + 1]]
                lat, lon = a[2] + (b[2] - a[2]) * f, a[3] + (b[3] - a[3]) * f
                bearing = (math.degrees(math.atan2((b[3] - a[3]) * math.cos(math.radians(lat)), b[2] - a[2])) + 360) % 360
                vid = f"V{trip}"
                if vehicle_filter and vid != vehicle_filter:
                    continue
                tid = f"{line}_{direction}_{trip}_{day.strftime('%Y%m%d')}"
                ahead = [{"stopSequence": k + 1, "stopId": s, "departure": {"time": int((begin + datetime.timedelta(minutes=HOP * k)).timestamp())}}
                         for k, s in enumerate(stops) if k > i]
                entities.append({"id": f"tu-{trip}", "tripUpdate": {"trip": {"tripId": tid, "startDate": day.strftime("%Y%m%d")}, "vehicle": {"id": vid}, "stopTimeUpdate": ahead}})
                entities.append({"id": f"v-{trip}", "vehicle": {"trip": {"tripId": tid}, "vehicle": {"id": vid},
                                                               "position": {"latitude": lat, "longitude": lon, "bearing": bearing, "speed": 6.5},
                                                               "timestamp": int(n.timestamp()) - 4, "occupancyStatus": "FEW_SEATS_AVAILABLE"}})
    if not vehicle_filter:
        entities.append({"id": "alert-1", "alert": {"activePeriod": [{"start": int(n.timestamp()) - 3600}],
                                                      "informedEntity": [{"stopId": "200553"}],
                                                      "headerText": {"translation": [{"text": "Lift buiten dienst", "language": "nl"}, {"text": "Lift out of order", "language": "en"}]},
                                                      "descriptionText": {"translation": [{"text": "De lift aan perron 1 is buiten dienst.", "language": "nl"}, {"text": "The lift at platform 1 is out of order.", "language": "en"}]}}})
    return {"header": {"gtfsRealtimeVersion": "2.0", "timestamp": int(n.timestamp())}, "entity": entities}


class H(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def send(self, code, obj):
        b = json.dumps(obj).encode()
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(b)))
        self.end_headers()
        self.wfile.write(b)

    def do_GET(self):
        u = urlparse(self.path)
        q = {k: v[0] for k, v in parse_qs(u.query).items()}
        path = unquote(u.path)
        key = self.headers.get("Ocp-Apim-Subscription-Key")
        if path.startswith("/gtfs/"):
            if key != GTFS_KEY:
                return self.send(401, {"statusCode": 401, "message": "Access denied due to invalid subscription key."})
            if q.get("tripid") == "lijnctrl-check":
                return self.send(200, {"header": {"gtfsRealtimeVersion": "2.0"}, "entity": []})
            return self.send(200, gtfs_feed(q.get("vehicleid")))
        if key != KEY:
            return self.send(401, {"statusCode": 401, "message": "Access denied due to invalid subscription key."})
        try:
            return self.route(path, q)
        except KeyError:
            return self.send(404, {"code": 404, "boodschap": "Niet gevonden"})

    def route(self, path, q):
        today = now().date()
        p = path.split("/")
        if path.startswith("/DLZoekOpenData/v1/zoek/haltes/"):
            term = p[-1].lower()
            hits = [n for n, s in STOPS.items() if all(w in (s[0] + " " + s[1]).lower() for w in term.split())]
            start = int(q.get("startIndex", 0))
            mx = int(q.get("maxAantalHits", 30))
            return self.send(200, {"aantalHits": len(hits), "haltes": [stop_json(n, swapped=True) for n in hits[start:start + mx]]})
        if path.startswith("/DLZoekOpenData/v1/zoek/lijnrichtingen/"):
            term = p[-1].lower().lstrip("t")
            out = []
            for line, info in LINES.items():
                if term == info[0].lower() or term in info[2].lower():
                    fg, bg, br = info[3]
                    for d in info[5]:
                        out.append({"entiteitnummer": ENTITY, "lijnnummer": line, "lijnNummerPubliek": info[0], "richting": d, "omschrijving": info[2] if d == "HEEN" else " - ".join(reversed(info[2].split(" - "))),
                                    "kleurVoorGrond": COLOURS[fg], "kleurAchterGrond": COLOURS[bg], "kleurAchterGrondRand": COLOURS[br]})
            return self.send(200, {"aantalHits": len(out), "lijnrichtingen": out})
        core = "/DLKernOpenData/api/v1"
        if not path.startswith(core):
            raise KeyError
        rest = path[len(core):].strip("/").split("/")
        if rest == ["entiteiten"]:
            return self.send(200, {"entiteiten": [{"entiteitnummer": "1", "omschrijving": "De Lijn Antwerpen"}, {"entiteitnummer": "2", "omschrijving": "De Lijn Oost-Vlaanderen"}]})
        if rest == ["kleuren"]:
            return self.send(200, {"kleuren": [{"code": k, "omschrijving": k, "hex": v} for k, v in COLOURS.items()]})
        if rest == ["gemeenten"]:
            return self.send(200, {"gemeenten": [{"gemeentenummer": 4, "omschrijving": "GENT"}, {"gemeentenummer": 41, "omschrijving": "ZWIJNAARDE", "hoofdGemeente": {"gemeentenummer": 4, "omschrijving": "GENT"}},
                                                 {"gemeentenummer": 42, "omschrijving": "OOSTAKKER", "hoofdGemeente": {"gemeentenummer": 4, "omschrijving": "GENT"}}, {"gemeentenummer": 7, "omschrijving": "EVERGEM"}]})
        if rest[0] == "gemeenten" and len(rest) == 3:
            town = {"4": "Gent", "41": "Zwijnaarde", "42": "Oostakker", "7": "Evergem"}[rest[1]]
            return self.send(200, {"haltes": [stop_json(n) for n, s in STOPS.items() if s[1] == town]})
        if rest[0] == "haltes":
            if rest[1] == "indebuurt":
                lat, lon = map(float, rest[2].split(","))
                radius = int(q.get("radius", 750))
                out = []
                for n, s in STOPS.items():
                    d = math.hypot((s[2] - lat) * 111_000, (s[3] - lon) * 70_000)
                    if d <= radius:
                        out.append({"type": "DELIJN", "id": n, "naam": s[0], "afstand": int(d), "geoCoordinaat": {"latitude": s[2], "longitude": s[3]},
                                    "links": [{"rel": "detail", "url": f"https://api.delijn.be/DLKernOpenData/api/v1/haltes/{ENTITY}/{n}"}]})
                out.sort(key=lambda x: x["afstand"])
                return self.send(200, {"haltes": out[:int(q.get("maxAantalHaltes", 30))]})
            if rest[1] == "lijst":
                keys = rest[2].split("_")
                nums = keys[1::2]
                if len(rest) == 4 and rest[3] == "real-time":
                    mx = int(q.get("maxAantalDoorkomsten", 5))
                    return self.send(200, {"halteDoorkomstenLijst": [{"halteDoorkomsten": [{"haltenummer": n, "doorkomsten": [x for x in departures_at(n, today, True, 90) if "VERSTREKEN" not in x["predictionStatussen"]][:mx]}]} for n in nums if n in STOPS]})
                return self.send(200, {"haltes": [stop_json(n) for n in nums if n in STOPS]})
            n = rest[2]
            STOPS[n]
            if len(rest) == 3:
                return self.send(200, stop_json(n))
            what = rest[3]
            if what == "real-time":
                mx = int(q.get("maxAantalDoorkomsten", 20))
                return self.send(200, {"halteDoorkomsten": [{"haltenummer": int(n), "doorkomsten": [x for x in departures_at(n, today, True, 90) if "VERSTREKEN" not in x["predictionStatussen"]][:mx]}]})
            if what == "dienstregelingen":
                day = datetime.date.fromisoformat(q.get("datum", today.isoformat()))
                return self.send(200, {"halteDoorkomsten": [{"haltenummer": n, "doorkomsten": departures_at(n, day, False)}]})
            if what == "lijnrichtingen":
                out = [{"entiteitnummer": ENTITY, "lijnnummer": line, "richting": d, "omschrijving": info[2]} for line, info in LINES.items() for d, stops in info[5].items() if n in stops]
                return self.send(200, {"lijnrichtingen": out})
            if what == "storingen":
                return self.send(200, {"storingen": disruptions_stop(n)})
            if what == "omleidingen":
                return self.send(200, {"omleidingen": []})
        if rest[0] == "lijnen":
            if rest[1] == "lijst":
                keys = rest[2].split("_")
                lines = [l for l in keys[1::2] if l in LINES]
                if len(rest) == 4 and rest[3] == "lijnkleuren":
                    return self.send(200, {"lijnLijnkleurCodesijst": [{"lijn": {"entiteitnummer": ENTITY, "lijnnummer": l}, "lijnkleurCodes": {"voorgrond": {"code": LINES[l][3][0]}, "achtergrond": {"code": LINES[l][3][1]}, "achtergrondRand": {"code": LINES[l][3][2]}}} for l in lines]})
                return self.send(200, {"lijnen": [{"entiteitnummer": ENTITY, "lijnnummer": l, "lijnnummerPubliek": LINES[l][0], "omschrijving": LINES[l][2], "vervoertype": LINES[l][1]} for l in lines]})
            line = rest[2]
            info = LINES[line]
            if len(rest) == 3:
                return self.send(200, {"entiteitnummer": ENTITY, "lijnnummer": line, "lijnnummerPubliek": info[0], "omschrijving": info[2], "vervoertype": info[1]})
            if len(rest) == 4:
                return self.send(200, {"lijnrichtingen": [{"entiteitnummer": ENTITY, "lijnnummer": line, "richting": d, "omschrijving": info[2] if d == "HEEN" else " - ".join(reversed(info[2].split(" - ")))} for d in info[5]]})
            direction = rest[4]
            stops = info[5][direction]
            what = rest[5]
            if what == "haltes":
                return self.send(200, {"haltes": [stop_json(n) for n in stops]})
            if what == "real-time":
                n = now()
                out = []
                for trip, start in trips_of(line, direction, today):
                    if start - datetime.timedelta(minutes=30) <= n <= start + datetime.timedelta(minutes=HOP * len(stops) + 2):
                        out.append({"ritnummer": trip, "bestemming": STOPS[stops[-1]][0], "doorkomsten": passages(line, direction, trip, start, today, True)})
                return self.send(200, {"ritDoorkomsten": out})
            if what == "rit":
                trip = rest[6]
                day = datetime.date.fromisoformat(q.get("datum", today.isoformat()))
                for t, start in trips_of(line, direction, day):
                    if t == trip:
                        return self.send(200, {"ritDoorkomsten": [{"ritnummer": t, "bestemming": STOPS[stops[-1]][0], "doorkomsten": passages(line, direction, t, start, day, False)}]})
                raise KeyError
            if what == "storingen":
                return self.send(200, {"storingen": disruptions_stop("200553") if line == "4" and direction == "HEEN" else []})
            if what == "omleidingen":
                return self.send(200, {"omleidingen": diversions_line(line, direction)})
        raise KeyError


if __name__ == "__main__":
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 8080
    ThreadingHTTPServer(("127.0.0.1", port), H).serve_forever()
