# The server

One program and a PostgreSQL database (15 or newer; tested with 17). It keeps what there is, where and how it is doing, and answers over
REST and MCP. First version: see the limits at the end.

## Start

```
export DATABASE_URL='postgresql://fleetcraft@db.example.org/fleetcraft?sslmode=verify-full'   # password in PGPASSWORD
cargo run --release -p fleetcraft-server -- token me administrator 90     # prints a token, once
cargo run --release -p fleetcraft-server -- serve                         # 127.0.0.1:8090
```

It makes its tables in the schema `fleetcraft` on the first start. There is no TLS in it: put a proxy in front before it is
reached from anywhere else. Run only one server for a database.

## Tokens

`Authorization: Bearer fct_...` on every request. A token has a role, an area and an end. It sees its area and what is
below; anything else does not exist for it. Only a hash is stored. Roles from least to most: `viewer`, `operator`,
`installer`, `maintainer`, `administrator`. An `adapter` stands apart: it brings events in and can read nothing.

## REST, under `/api/v1`

| Request | Role | |
|---|---|---|
| `GET /me` | any | name, role and area of the token |
| `GET /overview` | viewer | devices by state, number of alarms |
| `GET /areas`, `POST /areas` | viewer, maintainer | `{parent, name, site}`; the first area is made with the tables |
| `GET /places?area=`, `POST /places` | viewer, installer | `{area, name, lat, lon, accuracy_m, directions}` |
| `POST /places/ID/install` | installer | `{device}`; in a swap also `old_goes_to`: `in_stock`, `in_repair` or `retired` |
| `GET /places/ID/measurements` | viewer | `quantity, from, to, limit`; goes on over swaps |
| `GET /device-types`, `POST /device-types` | viewer, maintainer | `{id, name, hub, sensor, interval_s, battery?}` |
| `POST /device-types/ID/battery` | maintainer | the battery of the type, or `null`; see [metrics.md](metrics.md#batteries) |
| `GET /devices`, `POST /devices` | viewer, maintainer | search: `q, connection, life, area, after, limit`; new: `{id, type, area, interval_s}` |
| `GET /devices/ID` | viewer | state, places, last values; who hears it, or who needs it |
| `POST /devices/ID/life` | installer | `{life}`; takes it from its place if it is in one |
| `GET /next`, `GET /metrics`, `GET /findings`, `GET /devices/ID/metrics` | viewer | see [metrics.md](metrics.md) |
| `GET /alarms?ended=true` | viewer | active, or also the past ones |
| `POST /alarms/ID/acknowledge` | operator | |
| `GET /audit?before=&limit=` | maintainer | newest first |
| `GET /tokens`, `POST /tokens`, `POST /tokens/ID/revoke` | administrator | `{name, role, area, days}`; the secret is shown once |
| `POST /events` | adapter | a list of at most 10 000 events |

An error is `{"error": "..."}` with a fitting status.

### Events

```json
[{"kind": "heard", "device": "s1", "hub": "h1", "t": 1798675200000, "rssi": -87},
 {"kind": "measurement", "device": "s1", "t": 1798675200000, "quantity": "temperature", "value": 4.5, "unit": "C"},
 {"kind": "status", "device": "h1", "t": 1798675200000, "fw": "1.2.0", "battery_mv": 3600, "charge_used_mah": 12.5}]
```

`t` is milliseconds since 1970 at the origin. For a sensor, `heard` is what keeps it alive. For a hub, anything that comes
from it or through it. Sending the same event again is harmless, so an adapter that got no answer sends it again. The answer tells
how many were stored, and which devices are unknown: not registered, not installed, or outside the token's area.

## An AI

The server speaks MCP over HTTP at `/mcp`, with the same tokens. Make one with the role `viewer`. For Claude Code:

```
claude mcp add --transport http fleetcraft https://fleet.example.org/mcp --header "Authorization: Bearer fct_..."
```

The tools: `what_now`, `findings`, `fleet_metrics`, `device_metrics`, `overview`, `alarms`, `find_devices`, `device`, `areas`, `places`, `measurements`. All of them only read, whatever
the token may do elsewhere.

## A restart

The model's memory is stored every five minutes, at every move of a device and at the end. After a start the events since are read again. The server
was deaf while it was down, so it gives the hubs time to report before it calls any of them silent.

## Tested

31 December 2026, on one Mac with PostgreSQL on another machine of the same network, with 10 000 sensors and 500 hubs: 10 000
events stored in about 0.6 s, the overview in 36 ms, a search in 40 to 72 ms, and the same picture after the server was killed.
The tables were almost empty: speed with a year of data has not been measured.

```
FLEETCRAFT_TEST_DB=postgresql://user@host/fleetcraft_test cargo test
```

## Limits of this version

- No pages, no sign-in for people, no OpenAPI description, no adapters, no webhooks.
- Alarms: only silence. No severity, routing or maintenance windows.
- Old events are never removed or thinned out.
- The audit log cannot be changed through the server, and the database refuses it too, but the owner of the database can
  take that protection off. For more, copy the log elsewhere.
