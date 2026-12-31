# FleetCraft: working notes

## Decided (31 December 2026)

- Open from the first day, no paid edition, no income expected. We build it because we need it ourselves; anyone may use it.
- The user's AI installs it, looks after it and answers questions about the fleet.
- One organisation, one installation. No shared multi-tenant database.
- The model comes before the code: [docs/model.md](docs/model.md).
- Core in Rust, data in PostgreSQL.

## Proposed, not decided

- An MQTT broker for the messages, OpenID Connect for sign-in.
- An existing open update server as the engine of campaigns, if it proves itself in a trial. Otherwise our own.

## Order of work

1. Model reviewed.
2. *First version done:* a simulator of a fleet (hubs, sensors, breaks, a bad update) and the connection states, *unknown* included. The states
   are the hardest part to get right and the simulator tests everything after it.
3. *First version done:* core: areas, places, devices, reception, rights, audit log, alarms, REST and MCP. Still to do:
   OpenAPI description, sign-in for people, the first real adapter.
   Metrics and findings are done as well ([docs/metrics.md](docs/metrics.md)); they have not been tuned on a real fleet.
   So are battery forecasts, tried on three real discharges, and `what_now`: one list of work by site, with a page for it.
4. Hub and device pages.
5. Alarms: cause first, acknowledging, routing.
6. Provisioning, then installing and visits with a phone: location, floor plan, photos, tasks.
7. Campaigns, first on a test bench.
8. Budgets: energy from counters and measured figures, data split by purpose. The simulator gets both from the start.
9. SIMs: records and file import first, then the adapter of one operator, reading before changing.
10. Costs and billing: cost per SIM first, then agreements, closed periods and lines to a file.

## Open questions

- Is one main hub per sensor enough for the pages, or should all hubs be shown at once?
- How does a sensor that reports only on change tell that it is alive?
- Is a price per device enough, or is a price per customer or per site also needed at first?
- Which remote steps are safe enough to run without a person?
- Which accounting software comes first?
- Which operator's interface comes first?
- What is the smallest machine this should run on?
