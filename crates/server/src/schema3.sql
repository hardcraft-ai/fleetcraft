-- SPDX-License-Identifier: Apache-2.0
-- Version 3: batteries.

-- The battery as its owner described it, and the discharge curve learned from those that have run out.
alter table device_type add column battery jsonb, add column learned jsonb;

create table battery_day (
  device_id text not null references device,
  day date not null,
  mv_sum double precision not null,
  mv_count bigint not null,
  used_mah double precision,
  primary key (device_id, day)
);

-- Batteries that have been followed until they were empty: days from the start and mV.
create table battery_run (
  id bigint generated always as identity primary key,
  type_id text not null references device_type,
  device_id text not null references device,
  since date not null,
  ended date not null,
  days jsonb not null
);
create index battery_run_type on battery_run (type_id, ended);

-- What is known of the battery now in each device. Computed again every hour.
create table battery (
  device_id text primary key references device,
  at timestamptz not null,
  since date not null,
  last_day date not null,
  basis text,
  unknown text,
  charge_left double precision,
  per_day double precision,
  per_day_before double precision,
  empty_likely date,
  empty_earliest date,
  empty_latest date
);
