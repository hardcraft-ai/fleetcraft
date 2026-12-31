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

## Against a real network

December 2026 in one house: 7 mains-powered nodes on 2.4 GHz (nRF24) that send a numbered frame every 10 seconds, 5 receivers, 1.6
million frames. The numbers tell what was lost. (Some frames are extra
ones between the regular reports, so these losses are not the *delivery* of [metrics.md](metrics.md).)

- **Five of the nodes** lost 2 to 4 % when all receivers are counted together, in runs of 1.0 to 1.1 on average.
- **The two poor ones** lost 11 and 12 %, in runs of 1.1 and 1.4. The times when they were searching for the network are not in these figures.
- **A single receiver** loses much more, up to 94 % of a node it hears badly, and in runs of up to 18 on average.
- **Long runs are more common than the simulator makes them.** Of runs of four or more there were 2 to 10 times as many as Gilbert's model
  gives with the same mean. So `--burst 1.5` is closer to this network than 3 or 6, but it makes the tail too short.

The same frames through the rules:

| Rule | Sensor alarms in the month | of these for a silence under 2 min |
|---|---|---|
| each node by its own silence, 4 intervals | 4788 | 4568 |
| losses taken as independent | 116 | 68 |
| present, usual gaps learned | 77 | 36 |

There were 50 silences of more than 10 minutes. All were told: 16 as a sensor, 34 as a receiver or the site. 63 of
the 77 came when a node had lost the network and was searching for it.

An earlier version of this page said 32. The same transmission has a slightly different time at each receiver, and the rule took them
for separate ones, which made it too careful by accident. The simulator had hidden this: its hubs now have clocks of their own. The receivers' own heartbeats were not recorded; a receiver was taken to listen when it had heard anything in the minute.

The program for this is [replay.rs](../crates/model/examples/replay.rs). It takes recorded events, so anybody can try the
rules on their own network before trusting them.

## What it does not show

- The radio is invented, and only one real network has been compared, on one kind of radio.
- With three hubs and separate runs on each link, wrong alarms stay above the aim: when the best hub is down, the gaps
  of the remaining links are not known yet.
- Updates have no campaign yet, sleeping devices no commands, and there are no budgets.
