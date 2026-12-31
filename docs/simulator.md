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

Simulated only. 40 runs of a day for each row, 120 sensors, default faults. *Simple* judges each device by its own silence for
four intervals. *Wrong* is a living sensor called offline.

| Hubs per site | Loss on each link | Died | Found | Wrong | Alarms | Alarms, simple |
|---|---|---|---|---|---|---|
| 3 | 2 % | 286 | 286 | 0 | 366 | 2049 |
| 3 | 10 % | 286 | 286 | 1 | 367 | 2053 |
| 1 | 2 % | 299 | 299 | 0 | 379 | 3579 |
| 1 | 10 % | 299 | 299 | 18 | 397 | 3627 |
| 2 | 20 % | 269 | 269 | 15 | 365 | 2205 |

10 080 sensors and 504 hubs for a day, checked every minute: 9.3 million events in 10 seconds and 30 MB on an Apple
silicon Mac, on one core. That is the model alone, without a database or a network.

## What it does not show

- Losses are independent of each other. In a real network they come in bursts, which makes wrong alarms more likely.
- With one hub and a poor link the model is still too sure: the share is measured from only 20 transmissions.
- Updates have no campaign yet, sleeping devices no commands, and there are no budgets.
