# The simulator

A made-up fleet that breaks on purpose. The simulator knows the truth, so what the model concludes can be checked against it.

```
cargo run -p fleetcraft-sim                 # 3 sites, 9 hubs, 120 sensors, one day, one of each fault
cargo run -p fleetcraft-sim -- --help
cargo run -p fleetcraft-sim -- --events     # the events as JSON lines, for testing something else
```

The faults: a hub without power, a site without uplink, a sensor that dies, an update that silences a share of the sensors.
The same seed gives the same run. The radio is invented, and so is its range; no real network was measured.

## Results, 31 December 2026

Simulated only. 40 runs of two days for each row, 120 sensors reporting every 10 minutes, default faults. *Simple* judges each
device by its own silence for four intervals. *Wrong* is a living sensor called offline. *Delay* is from the death of a
sensor to its alarm: the mean, and the longest.

| Hubs per site | Loss on each link | Run of losses | Died | Found | Wrong | Alarms | Alarms, simple | Delay, min |
|---|---|---|---|---|---|---|---|---|
| 3 | 2 % | 1 | 286 | 286 | 0 | 366 | 2049 | 30, 49 |
| 3 | 10 % | 1 | 286 | 286 | 1 | 367 | 2053 | 30, 64 |
| 1 | 2 % | 1 | 299 | 299 | 0 | 379 | 3579 | 31, 53 |
| 1 | 10 % | 1 | 299 | 299 | 22 | 402 | 3689 | 47, 92 |
| 2 | 20 % | 1 | 269 | 269 | 10 | 360 | 2242 | 41, 107 |
| 3 | 10 % | 3 | 286 | 286 | 77 | 448 | 2335 | 36, 108 |
| 1 | 10 % | 3 | 299 | 299 | 58 | 465 | 16128 | 212, 610 |
| 1 | 10 % | 6 | 299 | 299 | 93 | 575 | 15712 | 524, 1870 |
| 3 | 10 %, all links at once | 3 | 246 | 246 | 47 | 395 | 14802 | 209, 601 |
| 3 | 10 %, all links at once | 6 | 246 | 246 | 87 | 477 | 14581 | 510, 1400 |

*Run of losses* is the mean number of transmissions lost in a row (`--burst`); 1 means that losses are independent.
`--shared` makes a loss hit all links of a sensor at once.

The first version of the rule took losses for independent. With runs of three and one hub it called 3206 living sensors
offline in 40 runs of one day. Learning each sensor's usual gaps brought that to 16. The price is time: where long gaps are usual, a
death is noticed only after hours. Until then the sensor is shown as *late*.

10 080 sensors and 504 hubs for a day with 10 % of losses in runs of three, checked every minute: 5.6 million receptions and
other events in 8 seconds on an Apple silicon Mac, on one core. That is the model alone, without a database or a network.

## What it does not show

- The radio is invented. How long the runs of losses are in a real network has to be measured there.
- With three hubs and separate runs on each link, wrong alarms stay above the aim: when the best hub is down, the gaps
  of the remaining links are not known yet.
- Updates have no campaign yet, sleeping devices no commands, and there are no budgets.
