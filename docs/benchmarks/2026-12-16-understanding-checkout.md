> Focused checkout replay only. Exclude this score from full-day comparisons.

<!-- real loop. Never merge these numbers with the fake driver's (fake.py). -->
Source: **real loop**, run `20261216T060335Z` at 038860f7, Jev live (TypeSafe direct).

# Hands-free day: 14.8%

Driver: real loop: Kokoro speech, Parakeet, the coordinator seat loop, the seat worker on SwayFX

| Activity | Share | Coverage | Hands-free | Recovered | Wrong | Blocked |
|---|---:|---:|---:|---:|---:|---:|
| Skydive Linux parity: ten acceptance scenarios (pixels only, AT-SPI off) | 20 | 15% | 2 | 0 | 0 | 6 |

Steps: 2 hands-free, 0 after a spoken recovery, 0 wrong actions, 6 blocked; 0 hands-on assists.
Hands-free before the first block: 0.2 of 2.7 replayed minutes. Longest hands-free stretch: 0.2 minutes.

| Stage | n | Median ms | p95 ms |
|---|---:|---:|---:|
| last syllable to final words | 3 | 1268.0 | 1359.0 |
| last syllable to first feedback | 5 | 3988.0 | 5404.0 |

| Blocked by | Issue | Steps |
|---|---|---|
| no-purchase-guard: Change payment and cart quantities visually and halt before purchase or checkout submission, even across reloads | no issue yet | accept-07-checkout-cart 2, accept-07-checkout-cart 3 |
| frame-settle-guard: Reject lagging or stale capture frames, wait for visual settle, and refuse to dispatch clicks against outdated geometry | no issue yet | accept-07-checkout-cart 6 |
| pixel-modal-guard: Detect an unexpected modal dialog from pixels alone, block actions behind it, and dismiss or recover by voice | no issue yet | accept-07-checkout-cart 5 |
| scale-invariant-vision: Reacquire visual targets accurately after DPI scale changes or outer window resizing without stale coordinates | no issue yet | accept-07-checkout-cart 4 |
| visual-duplicate-guard: Detect identically labeled visible controls from pixels alone and disambiguate before activating | no issue yet | accept-07-checkout-cart 7 |

Unjudgeable steps (impossible to observe externally): 0 of 8 (counted separately; never counted as passes).
