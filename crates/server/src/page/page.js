// SPDX-License-Identifier: Apache-2.0
// The page only shows what /api/v1/next answers. Everything from the server is set as text, never as HTML.
'use strict';
const $ = id => document.getElementById(id);
const NAMES = { now: 'Now', this_week: 'This week', next_trip: 'Next trip', while_there: 'While there', at_desk: 'At the desk' };
const EVERY = 2 * 60 * 1000;
let me = null, shown = null, asked = 0;

/** An element. Strings among the children become text. */
function el(name, given, ...children) {
  const e = document.createElement(name);
  Object.assign(e, given);
  e.append(...children.flat().filter(c => c !== null && c !== undefined && c !== ''));
  return e;
}

const many = (n, one) => `${n} ${one}${n === 1 ? '' : 's'}`;
const percent = x => typeof x === 'number' ? `${(x * 100).toFixed(x > 0.99 && x < 1 ? 1 : 0)} %` : 'an unknown share';
const tenth = x => typeof x === 'number' ? Math.round(x * 10) / 10 : 'many';
const words = s => String(s).replaceAll('_', ' ');
const who = s => String(s).replace(/ \(token \d+\)$/, '');
// A day without a time is a day in UTC, whatever the phone's own time zone is.
const day = d => new Date(d).toLocaleDateString(undefined, { day: 'numeric', month: 'short', timeZone: 'UTC' });
const moment = t => new Date(t).toLocaleString(undefined, { day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' });

function ago(t, now) {
  const min = Math.max(0, Math.round((new Date(now) - new Date(t)) / 60000));
  if (min < 120) return many(min, 'minute');
  return min < 48 * 60 ? many(Math.round(min / 60), 'hour') : many(Math.round(min / 1440), 'day');
}

function battery(b) {
  const parts = [];
  if (typeof b.percent_left === 'number') parts.push(`battery ${Math.round(b.percent_left)} % left`);
  const e = b.empty || {};
  if (e.likely) {
    const range = [e.earliest, e.latest].filter(Boolean).map(day).join(' to ');
    parts.push(`${e.likely_in_days < 0 ? 'was likely empty' : 'likely empty'} ${day(e.likely)}${range && ` (${range})`}`);
  } else if (e.earliest) {
    parts.push(`empty ${day(e.earliest)} at the earliest`);
  }
  const s = parts.join(', ');
  return s && s[0].toUpperCase() + s.slice(1);
}

const FINDINGS = {
  battery_ends: battery,
  uses_more_than_others: f => `Uses ${tenth(f.times_the_usual_of_its_type)} times the usual of its type`,
  uses_more_than_before: f => `Uses ${tenth(f.times_its_own_use_before)} times what it did before`,
  hub_hears_worse: f => `Hears ${percent(f.share_heard_lately)} of ${many(f.sensors, 'sensor')}, was ${percent(f.share_heard_earlier)}`,
  unsteady_hub: f => `Up ${percent(f.up)} of the time, ${many(f.breaks, 'break')}`
    + (f.sensors_only_it_hears_well ? `. Only it hears ${many(f.sensors_only_it_hears_well, 'sensor')} well` : ''),
  no_spare_hub: f => `Only it hears ${many(f.sensors_only_it_hears_well, 'sensor')} well`,
  getting_worse: f => `${percent(f.delivery_lately)} of its reports arrive, was ${percent(f.delivery_earlier)}`,
  poor_link: f => `${percent(f.delivery)} of its reports arrive`,
  alarm_repeats: f => `Has gone silent ${many(f.times, 'time')}`,
};

function reason(r, now) {
  if (!r.alarm) return (FINDINGS[r.finding] || (() => words(r.finding)))(r.figures || {});
  const heard = r.last_heard;
  let s = heard ? `Silent for ${ago(heard, now)}, last heard ${moment(heard)}` : `Alarm since ${moment(r.since)}`;
  if (r.sensors_unheard) s += `. ${many(r.sensors_unheard, 'sensor')} unheard because of it`;
  if (r.battery) s += `. ${battery(r.battery)}`;
  return s;
}

function task(t, now) {
  const open = t.reasons.find(r => r.alarm && r.id);
  const may = me && ['operator', 'installer', 'maintainer', 'administrator'].includes(me.role);
  const take = open && !t.acknowledged_by && may
    ? el('button', { type: 'button', onclick: e => acknowledge(open.id, e.target) }, "I'll take it") : null;
  const map = typeof t.lat === 'number' && typeof t.lon === 'number'
    ? el('a', { href: `https://www.google.com/maps/dir/?api=1&destination=${t.lat},${t.lon}`, target: '_blank', rel: 'noopener noreferrer' }, 'Directions') : null;
  const where = [t.place_name, t.area_name].filter(Boolean).join(', ');
  return el('div', { className: `task ${t.when}` },
    el('p', {}, el('span', { className: 'when' }, NAMES[t.when] || words(t.when)), t.device ? ` · ${t.device}` : ' · whole site'),
    el('h3', {}, t.do),
    where && el('p', { className: 'where' }, where),
    t.directions && el('p', { className: 'where' }, t.directions),
    el('ul', { className: 'why' }, t.reasons.map(r => el('li', {}, reason(r, now)))),
    (take || map || t.acknowledged_by) && el('div', { className: 'do' },
      take, t.acknowledged_by && el('span', { className: 'taken' }, `Taken by ${who(t.acknowledged_by)}`), map));
}

function site(s, now) {
  const along = Object.entries(s.take_along);
  return el('article', { className: s.when },
    el('header', {}, el('h2', {}, s.name || 'Site'), el('span', {}, NAMES[s.when] || words(s.when))),
    along.length > 0 && el('div', { className: 'take' }, 'Take along', el('ul', {}, along.map(([what, n]) => el('li', {}, `${n} × ${words(what).replace('li ion', 'Li-ion')}`)))) || null,
    s.tasks.map(t => task(t, now)),
    s.tasks_in_all > s.tasks.length ? el('a', { className: 'more', href: `#area=${s.area}` }, `All ${s.tasks_in_all} tasks`) : null);
}

function show(n) {
  shown = n;
  $('answer').textContent = n.answer;
  $('counts').replaceChildren(...['now', 'this_week', 'next_trip', 'at_desk'].map(w =>
    el('li', { className: n.sites_by_when[w] ? w : 'none' }, el('b', {}, String(n.sites_by_when[w])), NAMES[w])));
  $('sites').replaceChildren(...n.sites.map(s => site(s, n.at)));
  $('rest').hidden = n.other_sites.length === 0;
  $('rest').querySelector('ul').replaceChildren(...n.other_sites.map(s => el('li', { className: s.when },
    el('a', { href: `#area=${s.area}` }, s.name || 'Site', el('span', { className: 'when' }, `${NAMES[s.when]} · ${s.tasks_in_all}`)))));
  $('about').textContent = `${me.name}, ${me.role}. Updated ${moment(n.at)}.`
    + (n.counted_until ? ` Figures counted until ${moment(n.counted_until)}.` : '');
  $('up').hidden = area() === null;
  for (const id of ['work', 'foot', 'days', 'again']) $(id).hidden = false;
  $('enter').hidden = true;
}

const area = () => (/^#area=(\d+)$/.exec(location.hash) || [])[1] ?? null;

function notice(text) {
  $('notice').textContent = text;
  $('notice').hidden = !text;
}

async function ask(path, method = 'GET') {
  const headers = { authorization: `Bearer ${localStorage.getItem('fleetcraft-token')}` };
  const r = await fetch(`/api/v1${path}`, { method, headers, cache: 'no-store', signal: AbortSignal.timeout(30000) });
  const v = await r.json().catch(() => ({}));
  if (!r.ok) throw Object.assign(new Error(v.error || `The server answered ${r.status}.`), { status: r.status });
  return v;
}

/** Forgets everything that was seen with the token, not only the token. */
function leave(why = '') {
  asked += 1;
  localStorage.removeItem('fleetcraft-token');
  me = shown = null;
  for (const id of ['answer', 'counts', 'sites', 'about']) $(id).replaceChildren();
  $('rest').querySelector('ul').replaceChildren();
  for (const id of ['work', 'foot', 'days', 'again', 'up']) $(id).hidden = true;
  $('enter').hidden = false;
  notice(why);
}

async function load() {
  if (!localStorage.getItem('fleetcraft-token')) return leave();
  const mine = asked += 1;
  $('work').ariaBusy = 'true';
  $('again').disabled = true;
  try {
    const a = area();
    const [m, n] = await Promise.all([me || ask('/me'), ask(`/next?days=${$('days').value}${a === null ? '' : `&area=${a}`}`)]);
    if (mine !== asked) return; // Something newer has been asked since.
    me = m;
    show(n);
    notice('');
  } catch (e) {
    if (mine !== asked) return;
    if (e.status === 401) leave('This token is not valid, or it has ended. Ask for a new one.');
    else if (e.status === 403) leave(`This token cannot see the work: ${e.message}.`);
    else {
      const why = e.status ? e.message : 'The server cannot be reached.';
      notice(shown ? `${why} This list is from ${moment(shown.at)}.` : `${why} Try again in a moment.`);
    }
  } finally {
    if (mine === asked) {
      $('work').ariaBusy = 'false';
      $('again').disabled = false;
    }
  }
}

async function acknowledge(id, button) {
  button.disabled = true;
  let failed = '';
  try {
    await ask(`/alarms/${id}/acknowledge`, 'POST');
  } catch (e) {
    failed = e.status ? `Not taken: ${e.message}.` : 'Not known whether it was taken: the server cannot be reached.';
    button.disabled = false;
  }
  await load();
  if (failed && me) notice(failed);
}

/** A link that ends in #fct_... signs in. The part after # is never sent to the server; it is wiped from the address at once. */
function fromLink() {
  const token = (/^#(fct_[0-9a-f]+)$/.exec(location.hash) || [])[1];
  if (!token) return;
  history.replaceState(null, '', location.pathname);
  leave();
  localStorage.setItem('fleetcraft-token', token);
}

$('enter').addEventListener('submit', e => {
  e.preventDefault();
  localStorage.setItem('fleetcraft-token', $('token').value.trim());
  $('token').value = '';
  load();
});
$('leave').addEventListener('click', () => leave());
$('again').addEventListener('click', load);
$('days').addEventListener('change', load);
addEventListener('hashchange', () => { fromLink(); scrollTo(0, 0); load(); });
document.addEventListener('visibilitychange', () => { if (!document.hidden && shown) load(); });
setInterval(() => { if (!document.hidden && shown) load(); }, EVERY);
fromLink();
load();
