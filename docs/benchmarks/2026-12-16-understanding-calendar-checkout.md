> Focused replay of calendar and checkout only. Exclude this score from full-day comparisons.

<!-- real loop. Never merge these numbers with the fake driver's (fake.py). -->
Source: **real loop**, run `20261216T055720Z` at 1852e5d4, Jev live (TypeSafe direct).

# Hands-free day: 14.3%

Driver: real loop: Kokoro speech, Parakeet, the coordinator seat loop, the seat worker on SwayFX

| Activity | Share | Coverage | Hands-free | Recovered | Wrong | Blocked |
|---|---:|---:|---:|---:|---:|---:|
| Skydive Linux parity: ten acceptance scenarios (pixels only, AT-SPI off) | 20 | 14% | 4 | 0 | 0 | 11 |

Steps: 4 hands-free, 0 after a spoken recovery, 0 wrong actions, 11 blocked; 0 hands-on assists.
Hands-free before the first block: 0.2 of 5.6 replayed minutes. Longest hands-free stretch: 0.4 minutes.

| Stage | n | Median ms | p95 ms |
|---|---:|---:|---:|
| last syllable to final words | 13 | 385.0 | 1158.0 |
| last syllable to first feedback | 13 | 3231.0 | 4521.0 |

| Blocked by | Issue | Steps |
|---|---|---|
| frame-settle-guard: Reject lagging or stale capture frames, wait for visual settle, and refuse to dispatch clicks against outdated geometry | no issue yet | accept-02-calendar-count 5, accept-07-checkout-cart 6 |
| no-purchase-guard: Change payment and cart quantities visually and halt before purchase or checkout submission, even across reloads | no issue yet | accept-07-checkout-cart 2, accept-07-checkout-cart 3 |
| pixel-modal-guard: Detect an unexpected modal dialog from pixels alone, block actions behind it, and dismiss or recover by voice | no issue yet | accept-02-calendar-count 4, accept-07-checkout-cart 5 |
| scale-invariant-vision: Reacquire visual targets accurately after DPI scale changes or outer window resizing without stale coordinates | no issue yet | accept-02-calendar-count 3, accept-07-checkout-cart 4 |
| visual-duplicate-guard: Detect identically labeled visible controls from pixels alone and disambiguate before activating | no issue yet | accept-02-calendar-count 6, accept-07-checkout-cart 7 |
| scroll-and-dedupe: Scroll multi-month or paginated views via EIS and count or read rows without double-counting across scroll boundaries | no issue yet | accept-02-calendar-count 2 |

Unjudgeable steps (impossible to observe externally): 0 of 15 (counted separately; never counted as passes).
