# The FleetCraft model

Draft 0.1, 31 December 2026. Implemented so far: connection states, areas, places,
placements, roles with tokens, audit log, simple alarms ([server](server.md)). Figures are design targets, not measurements.

## Entities

```
Organisation (= one installation)
 |- User, Group -- Role binding (role + area)
 |- Device type -- Release, settings schema, health rules, description of measurements
 |- Team (in-house or contractor) -- Price list, areas, duty hours
 |- Customer -- Agreement (price list, from, to) -- Billing period -- Line
 |- Campaign (firmware or settings) -- Batch -- Result per device
 `- Area (a tree: country / site / building / floor)
     `- Place (a mounting point: name, coordinates or a spot on a floor plan)
         `- Placement (from, to) -- Device (hub, sensor or both)
                                     |- Reception: sensor x hub (RSSI, SNR, last heard)
                                     `- SIM fitting (from, to) -- SIM -- Subscription (operator, plan)
```

- **Organisation.** Own broker, database and processes. Data of two organisations never shares a table.
- **Area.** As deep as needed. Rights, rules and reports are inherited downwards.
- **Place and device are separate.** Measurements belong to the place, repairs to the device.
- **Hub is an ability**, not another kind of record. A device can be a hub and a sensor.
- **Reception is many to many.** The *main hub* of a sensor is computed from it. On a wire the relation is fixed.
- **Customer** is who pays for a device or a place, not who runs the installation. A customer can be given a login that
  sees only its own areas and invoices.
- **SIM and device are separate**, like place and device: a SIM moves, a device is swapped, a subscription ends.
- **Tags** are free key and value pairs, for searching and for choosing the targets of a campaign.

Life of a device: `made -> in stock -> installed -> in use <-> in repair -> retired`. A retired device loses its keys at
once; its history stays.

## From the factory to the wall

### Provisioning

Done once, before the device leaves for the field, on a bench or in production:

1. Read the identity from the device (chip number, radio address, SIM and modem numbers) and scan its label. The two are
   joined, and neither can be used twice.
2. Write the release and the settings of its type. Make its own keys; a private key never leaves the device if the device can
   make it itself.
3. Test: sensors, radio, current asleep, SIM. Results are kept as the device's birth record.
4. Ready only when the device has been heard through the real path with its own keys. Then it goes to stock.

An installer never types a key or a serial number. A device that is not provisioned cannot be installed.

### Installation

A plan can be made first: places on a map or floor plan, with the device type for each. The installer then fills it, or
makes a new place on the spot.

`scan the label -> choose or make the place -> mount -> reception and first reading -> photos -> done`

- **Reception before the screws:** the phone shows which hubs hear the device and how well, while it can still be moved.
- **First reading is looked at**, and compared with a reference meter where the type asks for it.
- **Done** needs the device heard, the location and the photos the type asks for. What is missing stays as an open task.
- Works without a network: the phone keeps the work and sends it later. Until the server has heard the device, the
  installation is *waiting*, not *done*.
- Every step is an event with time and person: provisioned, sent, installed, moved, swapped, removed. Nothing is overwritten,
  so the state of a site on any past day can be shown.

### Documentation of the place

| Item | Holds |
|---|---|
| **GPS** | coordinates, accuracy in metres, height if known, source (phone, device, typed on a map) |
| **Floor plan** | plan, its version, the point on it, floor, room, height from the floor |
| **In words** | "behind the pump, left of the door": often the fastest to follow |
| **Photos** | one from afar to find the place, one near to show the mounting and the label; before and after in a repair |
| **Access** | key, code holder, contact, hours, dangers; seen only by those who need it |

- **Indoors GPS is not enough**, so the floor plan point is the location there. A plan tied to the map by at least two known
  points, better three, gives coordinates to every point on it.
- **When a plan changes**, a new version is added. Points move with the reference points and are marked *to be checked*;
  the old version stays for the history.
- The location belongs to the place, so a swapped device inherits it. The photos of the mounting belong to the placement.
- A device with its own positioning is compared with its place: too far away means moved or stolen.
- Photos are made smaller, turned right and freed of hidden data except time and location, which are kept as fields.
  People and customers' secrets do not belong in them; a photo can be removed, and the removal is recorded.
- **AI helps, the person confirms:** reads the label from the photo, says if the photo is blurred or the label hidden, compares
  with the earlier photo of the same place and suggests what has changed.
- **Handover:** a report of the site with the plan, a list of devices, photos and first readings, made by one press.

## Connection

**Silence proves something only if somebody was listening.**

| State | When |
|---|---|
| waiting | registered, never heard |
| online | last message less than 2 x the device's own reporting interval ago |
| late | longer than that, but silence is not proven |
| offline | a hub: silent for more than 4 x its interval. A sensor: silence is proven |
| unknown | the hubs that hear the sensor are silent themselves |

Silence of a sensor is proven when a hub has listened without a break for more than 4 intervals, and a living sensor would
have stayed unheard for so long with a probability of less than 1 in 10 000. The probability is reckoned in two ways, and
the more forgiving one counts:

- from the share of the sensor's transmissions that each hub has heard before, less the uncertainty of that share. A hub
  that hears every message proves the silence soon, one that hears half needs many more, and one that heard the sensor
  once proves nothing.
- from the gaps the sensor has had before: how often one starts, and how often it goes on. Losses come in runs, so a sensor
  that is often unheard for two hours is not dead after two hours. A new sensor borrows the figures of the fleet.

A hub that has been away starts its listening from the beginning. The reasons are in [research.md](research.md).

Alarms follow: a silent hub is one alarm, a site whose every hub is silent is one alarm, and an unknown sensor is none. The
factors are defaults of the device type and can be changed. This part is implemented in [crates/model](../crates/model) and
tried in the [simulator](simulator.md).

## Health

Connection and health are separate: a device can be online and in poor condition. One card for every type, and what is not
known is shown as not known: battery and forecast, link, availability over 7 and 30 days, resets and the last reason, uptime,
firmware (now and wanted), settings (now and wanted), error counters, expiry of the certificate.

## Budgets: data and energy

Every device has two budgets, bytes per month and charge per day. Both are spent mostly by the same thing: sending. So both
are planned, followed and tuned together, with the same four figures: **planned** (from the device type), **measured** (from
the device and the operator), **forecast** and **limit**.

### Data

- Use is split by purpose: measurements, status, keeping the connection open, opening it (encryption), resending, updates,
  logs. A total says that something is wrong, the split says what.
- Three counts are compared: what the server received, what the device says it sent, what the operator bills. The operator
  also counts headers and resending, and may round each session up.
- Ways to use less, with the saving computed from the device's own traffic before anything is changed:

| Way | Price of it |
|---|---|
| Send several readings at once | they arrive later |
| Send on change, with a sign of life now and then | a steady curve has gaps that must be explained |
| Pack from a schema instead of JSON | both ends need the schema |
| Keep the connection, or resume the encryption, instead of opening anew | server keeps state |
| Longer interval between signs of life | a break is noticed later |
| Updates as differences, only when needed | more versions to build and test |
| Logs only when asked | the first fault may go unseen |

### Energy

- The device type holds measured figures: charge asleep, charge per reading, per message and per wake-up, each with the
  instrument and the conditions. A figure that is not measured is marked as an estimate.
- The device counts events and seconds in each state. Charge spent = counts x measured figures. A device with a current
  meter reports the real value, and the two are compared.
- Battery: capacity that can be used at the lowest temperature of the place, less self-discharge. Solar or other supply:
  what comes in per day, and how many dark days the store must last.
- Example with invented figures: 2 600 mAh, of which 80 % can be used; 5 uA asleep; 20 mAs per message. A message every
  10 minutes takes 0.92 mAh a day, about 6 years. Every 5 minutes: 1.72 mAh a day, about 3 years. Self-discharge not included.

| Finding | Usual reason |
|---|---|
| Uses more than others of its type in the same conditions | poor link and resending, a part that does not sleep, moisture |
| Uses more since a date | new version or new settings on that date |
| Spends more than it gains | shade, dirt, winter |
| Battery ends before the next planned visit | on the list for this visit |

Voltage, forecast and the two findings of use exist: see [Batteries](metrics.md#batteries). Charge per event, supply and dark
days do not yet.

### Together

- A change of settings shows its effect on both budgets, and on the monthly cost, before it is sent.
- A campaign compares the first batch with its own past: a version that works but doubles the energy use has failed.
- The hub matters: a sensor that must send at full power because its hub is far away spends its battery on it. The hub page
  shows which sensors would gain from a new hub or a better place.
- A device may save by itself when a budget runs low: longer interval, no logs, alarms as before. It reports that it does.
- One list for the field: batteries to change on the same trip, by area and date.

## SIMs and subscriptions

A few SIMs fit in a spreadsheet. With hundreds, nobody knows which one is in which device, which are paid for in vain and
which will stop at the end of the month.

- **SIM:** card number (ICCID), for an eSIM also the chip's number (EID), form (card, soldered, eSIM), the device it is in.
- **Subscription:** operator, plan, data allowance, price, end of contract, shared pool. State:
  `ordered -> in stock -> active <-> suspended -> ended`.
- **What was found, not what was typed.** The device reports its card and modem numbers, the operator reports the state and
  the use. FleetCraft compares both with its own records and shows the differences.

| Finding | Meaning |
|---|---|
| Active and paid, but in no device or silent for long | money for nothing |
| The card reports from another modem than expected | swapped in a repair, or stolen |
| Use far above others of the same type | fault in the firmware, a loop after an update, or misuse |
| The device is silent, but the operator sees the connection | fault in the device or the server, not in the network |
| The operator does not see it either | power, antenna, coverage or the subscription |
| Allowance runs out before the month does | forecast, told in time |
| The network the modem needs is to be closed | list of the devices to be changed, by date |

Bulk actions (activate, suspend, change plan) follow the rules of campaigns: a locked list, batches, an approval, an audit
entry. A suspended SIM silences a device that may be hard to reach, so the list shows what goes silent before the start.
An update over the mobile network shows its data use and estimated price before it starts.

Operators differ, so each has an adapter: `list`, `state`, `use`, `activate`, `suspend`. Where there is no interface, a file
is imported. Card and subscriber numbers are shown in full only to those who need them; PIN and PUK codes and eSIM keys are
not stored in the clear.

### SIMs used in many countries

- A subscription has a home operator and the networks it may visit. The device reports the network and the country it is in.
- Price and allowance can depend on the country, so use is kept per SIM, day, country and network.
- Some countries and operators limit permanent roaming. The rule is data (country, operator, longest stay), and a device
  that nears the limit is a finding. The rules must be checked with the operator; FleetCraft does not know the law.
- An eSIM can change operator without a visit. The change is a campaign: a test group first, and the old profile stays until
  the device has been seen through the new one.
- Findings: in a country it should not be in, in a costlier zone than planned, jumping between networks.

## Costs and billing the customer

Two sides that are never mixed: what the operator **charges us** and what we **charge the customer**.

| | Cost | Price |
|---|---|---|
| From | invoice or interface of the operator or contractor | agreement with the customer |
| Holds | monthly fee, use, overuse, activation, visits, parts, currency | monthly fee per device or SIM, included use, overuse, one-time fees |
| Belongs to | SIM, device or task | customer, by the place or device the SIM was in at the time |

1. **Who had it, when.** A line follows the dated records of placement and SIM fitting. A device moved in the middle of a month
   is divided between two customers by days. A swapped SIM does not break the customer's line.
2. **When billing starts and ends** is a term of the agreement: at activation, installation or first message. Stock,
   test devices and devices in repair have a rule of their own.
3. **A period is closed, then never changed.** A closed period can be computed again from the same data with the same
   result. Corrections, such as use that a visited network reports late, go to the next period as a line of their own.
4. **Every line can be explained:** which device, which days, which use, which price list. The customer can see it too.
5. **Check before sending:** devices without a customer, SIMs that cost but are not billed, lines sold below cost, a line that
   differs much from the month before, difference to the operator's invoice. A person approves.
6. Money is stored as decimal numbers with a currency, the exchange rate and its date with the line. Rounding once, on the line.

**FleetCraft makes the lines, not the invoice.** Invoice numbers, VAT, sending, payments, reminders and bookkeeping belong
to accounting software; the lines go there through an adapter or a file, and the state (sent, paid) comes back. Unpaid
invoices never suspend a device by themselves: a person decides, and sees what goes silent.

## Alarms

- States: `active -> acknowledged -> ended`. Acknowledging does not end an alarm; the cause going away does.
- Severity: info, attention, severe. Who is told, how and when follows from the area and the severity.
- **Cause first:** a fault of a hub, a site or an uplink silences what is behind it.
- A maintenance window silences an area or a device until a given time, never for good.
- Every rule has a delay and hysteresis.

## Campaigns: firmware and settings

1. Targets come from a search: type, area, tag, present version. The list is locked at the start.
2. Batches, for example 1, 10, 50 and 100 %. The first is a named test group.
3. A device has succeeded when it is back online with the new version and has stayed healthy for the waiting time.
4. A limit of failures stops the campaign. Going on is a person's decision.
5. Going back is a new campaign. A device goes back by itself if the new version cannot connect.
6. In a production area a second person approves the start. On by default.

Only signed releases; the device checks the signature. A release holds the version, a hash, the hardware it fits, the
changes and a list of components (SBOM). For battery devices also a lowest charge and a time window.

## Maintenance: from a distance first, on site when needed

An alarm says that something is wrong. A **task** says what is done about it, by whom and by when. Every task is either
remote or on site, and the difference matters: a visit costs far more than a command.

`alarm or plan -> remote steps -> solved | visit -> work done -> checked -> closed`

**Remote steps** are tried first, in the order the device type gives: ask for status, restart, restore settings, update or go
back (OTA, as a campaign or for one device), change the operator profile. Each has a limit of tries, so that a
device is not restarted for ever. Steps marked safe may run by themselves; the rest wait for a person.

**A visit is needed** when the remote steps are used up or the reason cannot be reached from a distance: an empty battery, a
hub without power or network, a broken or stolen device, a failed update that did not go back, moisture, a lid opened,
calibration due.

| A visit alarm holds | Why |
|---|---|
| Place, map, photo of the mounting, access and keys, contact | to find it and get in |
| Likely reason and what was already tried | not to do it again |
| Parts and tools, right device type, version and SIM | one trip, not two |
| How many devices are silent because of it, which customer | order of urgency |
| Time promised to the customer, time left | escalation when nobody takes it |
| Other work near by: batteries, calibrations, hubs to move | same trip |

- The alarm goes to whoever is on duty for the area. If it is not accepted in time, it goes to the next one.
- **On site with a phone:** scan the device, see its state, do the work, swap if needed. The phone works without a network
  and sends the work later. Before leaving, the device must have been heard with good reception: *checked* comes from the
  device, not from the person.
- The work leaves a record: who, when, what, parts, photos. It belongs to the device, and a swap starts a new placement.
- Someone working on a device silences its alarms until a given time.
- Planned work comes from the same list: battery forecast, calibration dates, certificates, networks to be closed.
- Time and parts can become lines for billing, if the agreement says so.

### A visit without a fault

Often the device works and that is why somebody must go: a trap has caught a rat, a bin is full, a tank is empty. The task
has a **reason**, *device* or *service*, and a service task never lowers the health of the device or its availability.

Example, pest control. The trap reports a catch. A rule of the device type makes a service task: remove the carcass, clean,
set the trap again.

- **Urgency grows with time**, and faster in warmth. Food premises come before a cellar. The rule is data: type of place,
  temperature if it is measured, longest time agreed with the customer.
- **Joining trips:** one catch in a store room may wait for tomorrow's round, a third in the same building may not.
- **A trap that has caught does not catch.** Until it is set again the place is unprotected, which is a cost of waiting.
- **Done** when the trap reports that it is set, not when the visit is marked as made.
- The record (place, time, catch, photo, who) is also the customer's report, and the visit a line for billing.
- A trap that has been silent is not the same as a trap with no catch: a sign of life proves that nothing was caught.
- Catches by place and week show where the animals come in, which is worth more to the customer than emptying traps.

### Is the visit worth it?

A visit costs money, so it is a decision and not a consequence of an alarm. The task shows both sides:

| Going costs | Not going costs |
|---|---|
| travel, hours, parts, a contractor's call-out fee | data or service missing, promise to the customer, penalty |
| less, if joined to other work near by | more, if the fault spreads or the hub silences others |

The choices are **go now**, **join to the next trip**, **wait** (until a date or a limit), **send a spare for the customer to
swap** and **retire the device**. FleetCraft proposes one with its reasons; a person with the right to spend decides, and the
decision is kept with the task. Below a set sum, or when the agreement promises a repair time, the decision can be made in
advance as a rule. A device that has cost more in visits than a new one is a finding.

### Own people or a contractor

- The doer is a **team**: in-house or a contractor, with its areas, skills, hours on duty and price list (hour, kilometre,
  call-out, fixed price per job). The same task goes to either.
- A contractor sees only the tasks given to it, and of those only what the work needs: place, access, device, instructions.
  No prices to the customer, no other customers, no measurements. Access ends with the task.
- A contractor accepts or declines, gives a time and reports the work in the same phone view, or through an interface to its
  own work order system.
- Estimate, order and actual cost are kept apart. The contractor's invoice is compared with the work reported and the
  device's own sign of being repaired.
- The cost goes to the device, the place and the customer. Whether the customer pays depends on the agreement: included,
  billed by the job, or billed when the customer caused it.

Figures to follow: cost of visits per device type, area and team;
share solved from a distance, visits per 100 devices a year, second visits for the same fault, time from
alarm to repair. They show which device type or place is costly to keep.

## Rights

A role is given for an area and holds for everything below it. Users and groups come from the organisation's own sign-in
(OpenID Connect).

Two more rights are given separately from the roles: **billing**, to see prices and costs, and **spending**, to order visits and
parts up to a given sum.

| Role | See | Acknowledge | Install, swap | Settings | Campaigns | Users |
|---|---|---|---|---|---|---|
| Viewer | x | | | | | |
| Operator | x | x | | | | |
| Installer | x | x | x | | | |
| Maintainer | x | x | x | x | x | |
| Administrator | x | x | x | x | x | x |

- **Tokens** for scripts and AI: never more than their maker's rights, with an area and an end date, revocable.
- **An AI token is a viewer by default.** With more rights it can draft a campaign; a person starts it.
- **Audit log:** who, what, when, before and after. Append only, also for administrators.

## Identity of a device

A serial number says who a device is but does not prove it. A hub proves itself with its own key and certificate (mutual
TLS), the key in a secure element where there is one. A sensor uses the key of its radio network. Keys are made per device
at provisioning; there are no shared passwords. Certificates come from the organisation's own authority, so renewing them
often costs nothing extra.

## Interfaces

| Interface | For |
|---|---|
| REST with OpenAPI | everything the pages can do |
| MCP server and skills | the user's AI: install, ask, find faults, prepare changes |
| Server-sent events | live view |
| MQTT, read only | measurements and states to other systems |
| Webhooks, signed | alarms, life of devices, campaigns |
| Export, CSV and Parquet | all data, any time |

### Adapters

An adapter turns the messages of one network into four events. The core knows nothing else.

```
heard        { device, hub, t, rssi?, snr? }
measurement  { device, t, quantity, value, unit }
status       { device, t, fw?, settings_version?, battery_mv?, charge_used?, bytes_sent?, counters?, uptime_s?, reset?, errors? }
reply        { device, t, command, ok, reason? }
```

Downwards there is one message: `command { device, id, kind, content, expires }`. For a sleeping device it waits for the
next wake-up. When an uplink breaks, the hub keeps the events and sends them later with their original times.

## Views

Overview, devices (search, saved views, bulk actions), budgets (data, energy), SIMs (state, use, cost, findings), tasks and visits (list, map, calendar), customers and billing periods (cost, price, margin, checks), hub (what it hears, what would go silent without it), device, map and
floor plan, live traffic, installing with a phone (scan, place, reception, photos), report of a site, campaigns, alarms,
audit log. State is shown with text or shape as well as colour.

## Design targets

| | Target |
|---|---|
| Size | 10 000 devices, 500 hubs, 5 000 SIMs, 200 sites in one installation |
| Load | 100 messages/s steady, 1 000/s after a break |
| Search | under 1 s with 10 000 devices |
| A change visible | under 5 s from the message |
| Buffer of a hub | at least 7 days |
