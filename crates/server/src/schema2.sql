-- SPDX-License-Identifier: Apache-2.0
-- Version 2: daily counts for the metrics. Days are UTC. Written together with the snapshot, so each event counts once.

alter table snapshot add column at timestamptz;

create table sensor_day (
  device_id text not null references device,
  day date not null,
  heard bigint not null,
  lost bigint not null,
  blind bigint not null,
  gaps bigint not null,
  longest bigint not null,
  primary key (device_id, day)
);
create index sensor_day_day on sensor_day (day);

create table link_day (
  device_id text not null references device,
  hub_id text not null references device,
  day date not null,
  heard bigint not null,
  rssi_sum double precision not null,
  rssi_count bigint not null,
  primary key (device_id, hub_id, day)
);
create index link_day_day on link_day (day);

create table hub_day (
  device_id text not null references device,
  day date not null,
  up_ms bigint not null,
  down_ms bigint not null,
  breaks bigint not null,
  primary key (device_id, day)
);
create index hub_day_day on hub_day (day);

create index alarm_raised on alarm (raised);
