# Agent-declared sources and generic evidence (Nod >= 0.6.0)

Nod has no built-in source list. The agent declares which sources exist; Settings and matter
chips show only those. All examples below use fabricated values.

## Declare sources

`nod ingest sources --json <file|->` (JSON-RPC / MCP: `ingest.sources`)

```json
{"schema":"v1","source":"agent","mode":"replace","sources":[
  {"id":"mail","label":"Mail","kind":"mail","icon":"mail","status":"ok","item_count":72,
   "synced_at":"2026-12-09T08:00:00Z"},
  {"id":"tracker","label":"Tracker","kind":"issue-tracker","icon":"code","status":"error",
   "item_count":0,"synced_at":"2026-12-09T07:00:00Z","error":"Token expired","url":"https://tracker.example.invalid/team"}
 ],"deleted":[]}
```

- `id` `[a-z0-9._-]{1,40}`, stable; `label` <= 40; `kind` free string <= 40 (Nod only
  special-cases `mail` and `calendar` for their evidence views; everything else is generic);
  `icon` optional, one of `mail|calendar|code|ticket|folder|doc|chat|people|bolt|dot` (unknown
  -> `dot`, with a warning); `status` `ok|error|stale` (default `ok`); `item_count` int;
  `synced_at` RFC 3339; `error` <= 300 when status is `error`; `url` optional https.
- `mode` `replace` (the full list; sources not listed disappear from Settings, together with
  their evidence items) or `merge` (upsert + `deleted: [ids]`). The list order is the display
  order; `merge` keeps existing positions and appends new sources.
- Pushing items (below) also bumps the source's `item_count` and `synced_at`; the agent may
  still push status.

## Evidence items

`nod ingest items --json <file|->` (JSON-RPC / MCP: `ingest.items`)

```json
{"schema":"v1","source_id":"tracker","mode":"merge","items":[
  {"id":"T-123","title":"Fix meter rounding","subtitle":"Open · Example team",
   "url":"https://tracker.example.invalid/T-123","timestamp":"2026-12-09T07:40:00Z",
   "fields":{"State":"Open","Owner":"Example Person"},"body":"plain text, optional"}
 ],"deleted":[]}
```

- `source_id` must be a declared source. `id` <= 200, unique per source; `title` <= 300
  (required); `subtitle` <= 300; `url` https; `timestamp` RFC 3339; `fields` flat
  string -> string map, at most 20 entries, values <= 500; `body` plain text <= 20000 (longer
  bodies are cut, with a warning).
- `mode` `merge` (+ `deleted`, item ids) or `replace` (all items of that source).

## Matter evidence refs

In `nod ingest matters`: `"sources": [{"source_id": "tracker", "id": "T-123", "label": "T 123"}]`.
`label` is optional (default: the item's title if Nod has it, else the id). Chips open the
item's evidence view.

Legacy refs `{type, ref, label, url}` stay accepted and map to source ids: `type` mail|thread
-> `mail`, event -> `calendar`, pr|issue -> `github`, arc -> `arc`, anything else -> a url-only
chip. Matters stored before 0.6.0 resolve the same way; no data migration is needed.

## Backward compatibility

- `nod ingest mail|calendar|arc` keep working as adapters into the sources `mail`, `calendar`
  and `arc` (kinds `mail`, `calendar`, `projects`) and declare that source if it is not declared
  yet. A local sync (for example the local Mail store) does the same and keeps the declared
  source's status and count current; disabling such a source removes an adapter-declared entry.
- An install from before 0.6.0 keeps showing its current sources (every enabled built-in
  source except AI, derived from its local source statuses, `origin: "legacy"`) until the agent
  declares sources. From the first declaration on, the agent's list wins.
- Agents should declare every source they deliver, including the adapter ones, so status and
  counts are theirs.

## Reading it back

- `nod sources [--json]` / `sources.list`: `{"sources": [declared…], "agent_declared": bool,
  "local": [local source statuses]}`. Each declared source carries `id, label, kind, icon,
  status, item_count, synced_at?, error?, url?, origin (agent|adapter|legacy), order`.
- `nod status [--json]`: as before, plus `declared_sources` and `agent_declared`.
