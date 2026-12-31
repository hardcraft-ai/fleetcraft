# Metrics and findings

Figures that tell whether the fleet does its work, and findings that tell what to mend first.

## Three counts, not two

Every transmission that a sensor should have made is one of these:

| Count | Meaning | Whose fault |
|---|---|---|
| heard | at least one hub heard it | |
| lost | nobody heard it, although the sensor's best hub was listening | the sensor or its link |
| nobody listening | the best hub was away | the hub, its power or its uplink |

**Delivery** = heard / (heard + lost). When a hub is away the delivery of its sensors does not fall, *somebody listening*
does. So a figure points at the thing to mend.

A silence that goes on counts up to this moment. A device that died before the period began is therefore in the figures, not missing from them.

## What there is

| Ask | REST, under `/api/v1` | MCP tool |
|---|---|---|
| Figures of the fleet or an area, with the period before | `GET /metrics?area=&days=30` | `fleet_metrics` |
| What to look at, and why | `GET /findings?area=&days=14&limit=` | `findings` |
| One device, day by day | `GET /devices/ID/metrics?days=30` | `device_metrics` |
| The state now for Prometheus | `GET /metrics` at the root, with a token | |

The fleet: delivery (all, median, worst tenth), share of sensors of at least 99 % and below 90 %, hubs up and their breaks;
alarms by kind, per 100 devices in 30 days, over in under 10 minutes, never acknowledged, median time to acknowledge and to
end, and the ten objects with the most alarms.

## Findings

| Finding | When | Proposal |
|---|---|---|
| `hub_hears_worse` | the hub hears at least 20 points less of 3 or more sensors than earlier in the period | antenna, cable, something put near the hub |
| `unsteady_hub` | up less than 99 %, or 3 breaks | power, uplink, a second hub |
| `getting_worse` | delivery of a sensor fell 5 points | battery, obstacle, a moved device |
| `alarm_repeats` | the same sensor offline 3 times | mend the cause once |
| `poor_link` | delivery below 90 % | move the sensor or add a hub |
| `no_spare_hub` | 5 sensors or more that only this hub hears well | add a hub if they matter |

They come in this order, the worst first within each. *Lately* is the last quarter of the period. Fewer than 50 transmissions say nothing
about a link, so such sensors are left out. The limits are the same for all and are guesses for now; they are not yet tuned on a real fleet.

## How they are counted

The model counts as events arrive, and the counts are added to daily tables in the same transaction that stores the
model's memory: every five minutes and at a stop. After a crash the events since are read again and nothing counts twice.
`counted_until` tells how fresh the figures are. Days are UTC.

Hubs have their own clocks. Times within 5 seconds, or a quarter of the interval if that is less, are the same transmission.

## Limits

- What a sensor sends besides its regular reports is not expected, so losing such a message is not seen. Delivery here is the
  share of *reports* that arrived, not of radio frames.
- If two hubs keep events over a break and send them later one after the other, what only the second one heard is counted as lost.
- Over a stop of the server hubs are counted neither up nor down.
- No battery, energy, data or cost figures yet.

## Tested

With 10 000 sensors, 500 hubs and 30 days of counts, the database on another machine: the fleet 0.7 s, findings 1.4 s, one
device 0.03 s. The daily tables grow by about 5 MB a day at that size.
