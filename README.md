# FleetCraft

FleetCraft is part of [Hardcraft](https://hardcraft.ai): open tools for embedded developers, designed with AI.

Fleet management for hubs, sensors and their SIMs: what devices there are, where they are, how they are doing, what version they run and
who may do what. For anyone with more devices than fit in one head, from one field of sensors to many sites.

> **Status:** started 31 December 2026, plan stage. The [model](docs/model.md) is a draft. A
> [simulator](docs/simulator.md) and the first [server](docs/server.md) run: devices, places, rights, alarms and an audit
> log over REST and MCP, battery forecasts, and one list of what to do now, also as a page for the phone. **There are no other pages, no sign-in for people and no adapters yet, and no real fleet has used it.**

## The idea

- **Your AI runs it.** It is meant to be installed, updated and asked by your own AI assistant: "which sensors need a
  battery before winter?", "why is the north field silent?". The pages are for looking, the interface is for both.
- **Everything is in the open version.** Roles, audit log, staged updates and single sign-on are part of the basic design.
  There is no paid edition.
- **Yours to run.** One organisation, one installation, one database. No fee per device, message or key.
- **Any network.** The core knows four events and one command. An adapter turns LoRaWAN, MQTT-SN, CAN or your own radio into them.
- **A way out.** All data can be exported, and a device can be pointed to another server from a distance.

## What it takes seriously

- A silent hub is **one** alarm, not one for each sensor behind it. The sensors are then *unknown*, not *offline*.
- A sensor can be heard by many hubs. The tree of hubs and sensors is computed from what was heard, never typed in.
- A sensor that reports once an hour is not late after ten minutes.
- Measurements belong to the place, repairs to the device. Swap a broken sensor and the curve goes on.
- A SIM is not a device. Which card is where, what it uses and what is paid for in vain comes from comparing the device,
  the operator and the records.
- An update has succeeded when the device is back, on the new version, and healthy. Not when the download ended.
- AI prepares, a person starts: an AI's access is read-only until the owner decides otherwise.
- Every device has a data budget and an energy budget. A change of settings shows what it does to the battery and to the bill
  before it is sent.
- A device is documented where it is: a point on the map or the floor plan, photos of it in place, the first reading and the
  reception at installation. The next person finds it.
- Faults are solved from a distance first. A visit gets the place, the likely reason, the parts and the other work near by,
  and is done when the device says so. Your own people or a contractor: a visit costs money, so a person decides.
- Monthly fees are billed from what happened: which device was with which customer on which days. FleetCraft makes the lines
  and can explain each of them; your accounting software makes the invoice.

## Read more

- [The model](docs/model.md): devices, places, provisioning and installation, data and energy budgets, SIMs, billing, health, alarms, updates, maintenance, rights, interfaces.
- [The server](docs/server.md): starting it, the page, the interface, connecting an AI.
- [Metrics, findings and what to do now](docs/metrics.md): how the fleet does, when batteries end, and one list of work by site.
- [Research](docs/research.md): papers on the same questions, and what was taken from them.
- [The simulator](docs/simulator.md): a fleet that breaks on purpose, and what the model makes of it.
- [Working notes](FLEETCRAFT.md): what is decided, what is open, what comes first.
- [llms.txt](llms.txt): the same in short, for AI assistants.

## Take part

Do you look after a fleet of devices, and is something here wrong or missing? Open an
[issue](https://github.com/hardcraft-ai/fleetcraft/issues). Nothing is sold here; billing is for
those who run a fleet for their own customers.

**Not a safety system:** do not rely on it for alarms that protect people.

## Licences

Code: Apache-2.0 ([LICENSE](LICENSE)). Documentation: CC BY 4.0 ([docs/LICENSE](docs/LICENSE)).
Original work only: [CONTRIBUTING.md](CONTRIBUTING.md).
