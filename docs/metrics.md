# Metrics, findings and what to do now

Figures that tell whether the fleet does its work, findings that tell what is wrong, and one list that tells what to do.

## What should I do now?

The server's own page at `/`, `GET /next`, or the MCP tool `what_now`. Alarms, findings and battery forecasts in one list **by site**, because the costly thing is the trip,
not the task. The answer begins with one sentence, for example *"3 sites to visit: 1 now, 0 this week, 2 on the next trip. Start with North: ..."*

| When | What |
|---|---|
| `now` | a silent site; a silent hub whose sensors nobody else hears |
| `this_week` | a silent sensor or hub; a hub that hears worse, or breaks often and is needed; a battery likely to end in 7 days |
| `next_trip` | a battery that may end in 30 days (`days`); a poor or worsening link; an alarm that repeats |
| `while_there` | a battery likely to end in three times that. Told only if the site has something to go for |
| `at_desk` | looked into without going: a device that uses more than others, a hub without a spare |

- A device is one task with all its reasons. The most urgent says what to do.
- A sensor that went silent when its battery may have been empty is a battery to change, not a sensor to replace.
- `take_along` counts the batteries and spares for the trip. Each task has its place, directions and location.
- If every hub is silent at once, that is told first: the fault is then in what they share.
- What somebody has acknowledged comes after what nobody has.
- Five sites are told in full and ten tasks of each, the other sites by name. With `area` all tasks of a site come.
- It proposes. It sends nobody and changes nothing. What a visit costs and when the next one is it does not know yet.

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
| What to do now | `GET /next?area=&days=30&limit=5` | `what_now` |
| Figures of the fleet or an area, with the period before | `GET /metrics?area=&days=30` | `fleet_metrics` |
| What to look at, and why | `GET /findings?area=&days=14&limit=` | `findings` |
| One device, day by day | `GET /devices/ID/metrics?days=30` | `device_metrics` |
| The state now for Prometheus | `GET /metrics` at the root, with a token | |

The fleet: delivery (all, median, worst tenth), share of sensors of at least 99 % and below 90 %, hubs up and their breaks;
alarms by kind, per 100 devices in 30 days, over in under 10 minutes, never acknowledged, median time to acknowledge and to
end, and the ten objects with the most alarms; batteries that may end in 30 and 90 days, median and worst tenth of days left, and how many are not known.

## Findings

| Finding | When | Proposal |
|---|---|---|
| `hub_hears_worse` | the hub hears at least 20 points less of 3 or more sensors than earlier in the period | antenna, cable, something put near the hub |
| `battery_ends` | the earliest end is within 30 days | take a battery along before that day |
| `unsteady_hub` | up less than 99 %, or 3 breaks | power, uplink, a second hub |
| `getting_worse` | delivery of a sensor fell 5 points | battery, obstacle, a moved device |
| `uses_more_than_others` | the use is 1.5 times the median of its type by the device's own count, 2.5 times by voltage; 5 devices or more | link, settings, version, moisture |
| `uses_more_than_before` | the same against its own use earlier with this battery | what changed |
| `alarm_repeats` | the same sensor offline 3 times | mend the cause once |
| `poor_link` | delivery below 90 % | move the sensor or add a hub |
| `no_spare_hub` | 5 sensors or more that only this hub hears well | add a hub if they matter |

They come roughly in this order, the worst first within each. *Lately* is the last quarter of the period. Fewer than 50 transmissions say nothing
about a link, so such sensors are left out. The limits are the same for all and are guesses for now; they are not yet tuned on a real fleet.

## Batteries

Tell what battery a type has: `POST /device-types/ID/battery` with
`{"chemistry": "li_ion", "cells": 1, "capacity_mah": 2850, "empty_mv": 3365}`. `empty_mv` is where the *device* stops, not the cell.
Chemistry is `li_ion`, `alkaline`, `nimh`, `li_socl2`, `lifepo4` or `other`; an own `curve` is a list of `[mV, percent left]`.
Devices tell `battery_mv`, or better `charge_used_mah`, in their status.

What is left comes from the first of these that there is:

1. `charge_counter`: the device counts what it has used. Needs `capacity_mah`.
2. `learned_curve`: how batteries of the same type have run out in this fleet. The first one that is followed to the end teaches the rest.
3. `given_curve`: the owner's own.
4. `general_curve`: for lithium-ion only, measured at a light load of about 2 mA.

The voltage of `li_socl2` and `lifepo4` stays the same until the end, so without a counter their end is *not known*, and that is what is said.

The use is the middle slope of the last days in which 15 percent was used, at least 7 days. The end is given as likely, earliest
and latest. A rise of the voltage by 2.5 % is a new or charged battery and starts a new count. Computed every hour.

**Tried on real batteries.** Three 18650 cells in real sensors, each followed from charged to empty in 30 to 60 days
([data](../crates/model/tests/data/li_ion_runs.csv)). On each day the end was forecast with a curve learned from the other two:

| 101 forecasts | |
|---|---|
| Median error | 3.2 days |
| True end inside the range given | 93 |

A common voltage table for lithium-ion, tried on the same cells, promised about 1.6 times too long. Three cells at room temperature are
few: the figures say that the way works, not how well it does in your fleet. The general curve comes from the same three cells, and it told how full each was at the start.

The voltage tells the *use* only roughly: with an even use it looked anything from half to twice of what it was before. That is
why "uses more" needs 2.5 times by voltage. A device that counts its own charge is far better here.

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
- Cold lowers the voltage and the capacity. This is not corrected: in autumn a battery looks emptier than it is.
- A battery charged little by little, as by a solar panel, has no end to forecast. Gain against use is not computed yet.
- Without a general or given curve the first battery is taken as full when it was first seen.
- No data or cost figures yet.

## Tested

With 10 000 sensors, 500 hubs and 30 days of counts, the database on another machine: the fleet 0.7 s, findings 1.4 s, one
device 0.03 s. With a year of battery readings from each: what to do now 1.8 s, computing the batteries once an hour 16-18 s. The daily tables grow by about 5 MB a day at that size.
