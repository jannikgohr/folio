---
title: Offline sync for the field app
status: draft
owners: [lin, tobi]
updated: 2026-05-12
---

# Offline sync for the field app

## Problem

Inspectors fill in forms in basements and barns. The app loses whatever they type when the
connection drops, and support gets about **30 tickets a month** about it.

## Goals

1. Forms can be filled in and saved with no connection at all.
2. When the connection comes back, changes go up without the inspector doing anything.
3. Two inspectors editing the same site report don't overwrite each other.

### Non-goals

- Real-time presence. Nobody asked for it.
- Syncing photos in the first version. They go up over Wi-Fi only, as today.

## Options

| Option | Effort | Conflicts | Notes |
|:-------|:------:|:----------|:------|
| Queue of requests, replay on reconnect | S | last write wins | what most apps do |
| CRDT per form (Yjs or Automerge) | L | merged | bigger payloads |
| Server-side merge with field timestamps | M | per field | needs clock sanity |

We go with the **third** option for now. Field-level timestamps cover 95% of the cases we saw
in the ticket sample, and the CRDT route can come later if it doesn't hold up.

## Milestones

- [x] Ticket sample analysis (Lin)
- [ ] Local store with SQLite
  - [x] Schema
  - [ ] Migration from the old cache
  - [ ] Encryption at rest
- [ ] Sync endpoint
  1. accept a batch of field changes
  2. answer with the merged form
  3. log conflicts for the dashboard
- [ ] Beta with three inspectors

## Open questions

- What does "the same site report" mean when one inspector duplicated it?
- How long do we keep unsent changes on a device that never comes back online?[^retention]

[^retention]: Legal says 90 days for the forms, but they want to check the photo rules too.

## Sequence

```mermaid
sequenceDiagram
    participant App
    participant Store as Local store
    participant API
    App->>Store: save field
    Note over App,Store: works offline
    Store-->>API: batch on reconnect
    API-->>Store: merged form
    Store-->>App: refresh
```
