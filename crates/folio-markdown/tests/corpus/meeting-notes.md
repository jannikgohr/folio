# Weekly sync, 2026-03-04

Present: @mara, @tobi, @lin, me. @jules sent notes by mail.

## Last week

- [x] Move the staging database to the new host
- [x] Write up the outage from Thursday, see [[Incidents/2026-02-26 queue stall|the queue stall]]
- [ ] Rotate the deploy keys
  - blocked on access to the old vault
  - @tobi asks IT again on Monday
- [ ] Draft the Q2 roadmap

## Discussion

### Release train

Mara wants to cut releases every two weeks instead of "when it feels ready". Lin worried about the
migrations, which still need a person to watch them. We agreed to try it for one quarter.

> [!warning] Migrations
> Nobody runs `migrate --apply` on Friday afternoons. Not even a small one.
>
> - check the lock timeout first
> - announce in #ops
> - keep the rollback script open in a second terminal

### Hiring

Two candidates left for the backend role. Notes are in the hiring folder, not here.

### Budget

| Item | Q1 | Q2 (planned) | Owner |
|:-----|---:|-------------:|:-----:|
| Hosting | 4,200 € | 4,600 € | @lin |
| CI minutes | 380 € | 500 € | @tobi |
| Conference trip | — | 1,900 € | @mara |
| **Total** | **4,580 €** | **7,000 €** | |

The trip is not approved yet.

## Action items

1. Tobi: rotate the deploy keys by **Friday**
2. Lin: compare two hosting offers, cheap one *and* the one with EU-only storage
3. Me: send the roadmap draft before the next sync
   - include the release train trial
   - ask Jules about the mobile timeline

Next sync: 2026-03-11, same room.
