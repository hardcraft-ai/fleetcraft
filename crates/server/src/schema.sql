-- SPDX-License-Identifier: Apache-2.0
-- FleetCraft, version 1. Runs once, in a schema of its own.

create table area (
  id bigint generated always as identity primary key,
  parent_id bigint references area,
  name text not null check (name <> ''),
  -- A site has a network of its own: when all its hubs are silent, that is one alarm.
  site boolean not null default false,
  unique nulls not distinct (parent_id, name)
);
create unique index one_root on area ((true)) where parent_id is null;
insert into area (name) values ('Everything');

-- The area and everything below it.
create function below(top bigint) returns setof bigint language sql stable as $$
  with recursive b as (select id from area where id = top union all select a.id from area a join b on a.parent_id = b.id)
  select id from b
$$;

create table place (
  id bigint generated always as identity primary key,
  area_id bigint not null references area,
  name text not null check (name <> ''),
  lat double precision check (lat between -90 and 90),
  lon double precision check (lon between -180 and 180),
  accuracy_m real check (accuracy_m >= 0),
  directions text,
  check ((lat is null) = (lon is null)),
  unique (area_id, name)
);

create table device_type (
  id text primary key check (id ~ '^[A-Za-z0-9._-]{1,64}$'),
  name text not null,
  hub boolean not null,
  sensor boolean not null,
  interval_s integer not null check (interval_s between 1 and 31536000),
  check (hub or sensor)
);

create table device (
  id text primary key check (id ~ '^[A-Za-z0-9._:-]{1,64}$'),
  type_id text not null references device_type,
  -- Where the device is, or where it was last.
  area_id bigint not null references area,
  interval_s integer check (interval_s between 1 and 31536000),
  life text not null default 'in_stock' check (life in ('made', 'in_stock', 'installed', 'in_use', 'in_repair', 'retired'))
);
create index device_area on device (area_id);

create table placement (
  id bigint generated always as identity primary key,
  device_id text not null references device,
  place_id bigint not null references place,
  since timestamptz not null,
  until timestamptz,
  check (until >= since)
);
create unique index one_place_at_a_time on placement (device_id) where until is null;
create unique index one_device_at_a_time on placement (place_id) where until is null;
create index placement_place on placement (place_id, since);

-- Everything the adapters have told. The key makes sending the same event again harmless.
create table event (
  seq bigint generated always as identity primary key,
  arrived timestamptz not null,
  t timestamptz not null,
  kind text not null,
  device_id text not null references device,
  hub_id text not null default '',
  about text not null default '',
  body jsonb not null,
  unique (device_id, kind, about, hub_id, t)
);

-- The model's memory, so that a restart reads only the events after it.
create table snapshot (one boolean primary key default true check (one), seq bigint not null, fleet jsonb not null);

create table alarm (
  id bigint generated always as identity primary key,
  kind text not null,
  object text not null,
  area_id bigint not null references area,
  silenced integer not null default 0,
  raised timestamptz not null,
  acknowledged timestamptz,
  acknowledged_by text,
  ended timestamptz
);
create unique index one_active_alarm on alarm (kind, object) where ended is null;

create table token (
  id bigint generated always as identity primary key,
  name text not null check (name <> ''),
  hash bytea not null unique,
  role text not null check (role in ('adapter', 'viewer', 'operator', 'installer', 'maintainer', 'administrator')),
  area_id bigint not null references area,
  created timestamptz not null,
  expires timestamptz,
  revoked timestamptz
);

create table audit (
  seq bigint generated always as identity primary key,
  t timestamptz not null,
  who text not null,
  action text not null,
  object text not null,
  area_id bigint not null references area,
  before jsonb,
  after jsonb
);
create function append_only() returns trigger language plpgsql as $$
begin raise exception 'the audit log can only be added to'; end $$;
create trigger append_only before update or delete or truncate on audit for each statement execute function append_only();
