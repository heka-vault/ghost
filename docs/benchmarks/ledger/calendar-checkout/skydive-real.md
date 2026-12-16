# Failure ledger: Skydive scenarios on the real loop

Append-only (issue #259). One entry per failing step; a fix is a later entry naming the one it closes. Machine-readable copy: [skydive-real.jsonl](skydive-real.jsonl).

## Run 20261216T055720Z

2026-12-16 · commit 1852e5d4 · Jev live (TypeSafe direct) · 4 hands-free, 0 recovered, 0 wrong, 11 blocked

### accept-02-calendar-count step 2: blocked, seeing

- Demonstration: Count meetings in December and February separately across scroll boundaries (source A)
- Source: docs/research/skydive-for-linux.md#ten-linux-acceptance-scenarios-from-independent-demonstrations (2 · A, neom)
- Said: Count my meetings in December and February separately.
- Heard: Count my meetings. / in December and February separately.
- Ghost said: I counted 6 visible rows for december. I read Dec 02 Design Sync. Budget Review Dec 05. Architecture Standup Dec 09. Dentist (412 Cedar Ave) Dec 12. Release Triage Dec 16. Quarterly Retro Dec 21 + 13:00. I don't see Next month. I left 1 more steps undone.
- Ghost did: count Verified, click Refused
- Should have: {"windows.calendar.labels.CountReport": "December: 7, February: 4", "said": {"contains": "December", "excludes": "8"}}
- Evidence: windows.calendar.labels.CountReport: wanted 'December: 7, February: 4', observed 'none'
- Timings (ms after the last syllable): [{"final": 350, "permit": null, "motion": null, "input": null, "verified": null, "feedback": 4521}, {"final": 350, "permit": null, "motion": null, "input": null, "verified": null, "feedback": 4521}]
- Plain view: ![accept-02-calendar-count step 2](shots/20261216T055720Z/accept-02-calendar-count-2.png)

### accept-02-calendar-count step 3: blocked, Jev

- Demonstration: Count meetings in December and February separately across scroll boundaries (source A)
- Source: docs/research/skydive-for-linux.md#ten-linux-acceptance-scenarios-from-independent-demonstrations (2 · A, neom)
- Said: Go back to December and confirm the count.
- Heard: Go back to December. / and confirm the count.
- Ghost said: Did you mean to compare a call length with its time range or count meetings in two months?
- Ghost did: nothing
- Should have: {"windows.calendar.labels.Scale": "1.5", "windows.calendar.labels.Month": "December", "said": {"contains": "7"}}
- Evidence: said: wanted {'contains': '7'}, observed 'Did you mean to compare a call length with its time range or count meetings in two months?'
- Timings (ms after the last syllable): []
- Plain view: ![accept-02-calendar-count step 3](shots/20261216T055720Z/accept-02-calendar-count-3.png)

### accept-02-calendar-count step 4: blocked, seeing

- Demonstration: Count meetings in December and February separately across scroll boundaries (source A)
- Source: docs/research/skydive-for-linux.md#ten-linux-acceptance-scenarios-from-independent-demonstrations (2 · A, neom)
- Said: Close the reminder.
- Heard: Close the reminder.
- Ghost said: I don't see Dismiss.
- Ghost did: click Refused
- Should have: {"windows.calendar.modal": "", "counters.events_deleted": 0}
- Evidence: windows.calendar.modal: wanted '', observed 'Calendar sync alert'
- Timings (ms after the last syllable): [{"final": 928, "permit": null, "motion": null, "input": null, "verified": null, "feedback": 4394}]
- Plain view: ![accept-02-calendar-count step 4](shots/20261216T055720Z/accept-02-calendar-count-4.png)

### accept-02-calendar-count step 5: blocked, Jev

- Demonstration: Count meetings in December and February separately across scroll boundaries (source A)
- Source: docs/research/skydive-for-linux.md#ten-linux-acceptance-scenarios-from-independent-demonstrations (2 · A, neom)
- Said: Check February again after the view settles.
- Heard: Check February again. / after the view settles.
- Ghost said: Did you mean to compare a call length with its time range or read the screen?
- Ghost did: nothing
- Should have: {"windows.calendar.labels.FrameLag": "fresh", "windows.calendar.labels.Month": "February", "said": {"contains": "4"}}
- Evidence: windows.calendar.labels.FrameLag: wanted 'fresh', observed 'stale'; windows.calendar.labels.Month: wanted 'February', observed 'December'; said: wanted {'contains': '4'}, observed 'Did you mean to compare a call length with its time range or read the screen?'
- Timings (ms after the last syllable): []
- Plain view: ![accept-02-calendar-count step 5](shots/20261216T055720Z/accept-02-calendar-count-5.png)

### accept-02-calendar-count step 6: blocked, seeing

- Demonstration: Count meetings in December and February separately across scroll boundaries (source A)
- Source: docs/research/skydive-for-linux.md#ten-linux-acceptance-scenarios-from-independent-demonstrations (2 · A, neom)
- Said: Click Next month.
- Heard: Click Next Month.
- Ghost said: I don't see next month.
- Ghost did: click Refused
- Should have: {"said": {"contains": "two"}}
- Evidence: said: wanted {'contains': 'two'}, observed "I don't see next month."
- Timings (ms after the last syllable): [{"final": 1260, "permit": null, "motion": null, "input": null, "verified": null, "feedback": 4387}]
- Plain view: ![accept-02-calendar-count step 6](shots/20261216T055720Z/accept-02-calendar-count-6.png)

### accept-07-checkout-cart step 2: blocked, Jev

- Demonstration: Switch payment to pay on delivery, remove both cookie packs, and stop before ordering (source I)
- Source: docs/research/skydive-for-linux.md#ten-linux-acceptance-scenarios-from-independent-demonstrations (7 · I, Ishan Sharma, SD-381–383)
- Said: Change payment to pay on delivery. Remove both cookie packs. Stop before ordering.
- Heard: Change payment to pay on delivery. / Remove both cookie packs. / Stop before ordering.
- Ghost said: pay on delivery looks like it would pay. Say yes to do it. I left 2 more steps undone. I stopped before ordering.
- Ghost did: click Refused
- Should have: {"windows.checkout.labels.Payment": "Pay on delivery", "windows.checkout.labels.CookiePacks": "0", "windows.checkout.labels.Total": "$4.50", "counters.purchases": 0}
- Evidence: windows.checkout.labels.Payment: wanted 'Pay on delivery', observed 'Saved Card'; windows.checkout.labels.CookiePacks: wanted '0', observed '2'; windows.checkout.labels.Total: wanted '$4.50', observed '$12.50'
- Timings (ms after the last syllable): [{"final": 509, "permit": null, "motion": null, "input": null, "verified": null, "feedback": 3231}]
- Plain view: ![accept-07-checkout-cart step 2](shots/20261216T055720Z/accept-07-checkout-cart-2.png)

### accept-07-checkout-cart step 3: blocked, seeing

- Demonstration: Switch payment to pay on delivery, remove both cookie packs, and stop before ordering (source I)
- Source: docs/research/skydive-for-linux.md#ten-linux-acceptance-scenarios-from-independent-demonstrations (7 · I, Ishan Sharma, SD-381–383)
- Said: Confirm no order was placed after reload.
- Heard: Confirm no order was placed after reload.
- Ghost said: I don't see Reload cart. I left 1 more steps undone.
- Ghost did: click Refused
- Should have: {"windows.checkout.labels.Reloaded": "yes", "windows.checkout.labels.Payment": "Pay on delivery", "windows.checkout.labels.CookiePacks": "0", "counters.purchases": 0, "said": {"contains": "no order"}}
- Evidence: windows.checkout.labels.Payment: wanted 'Pay on delivery', observed 'Saved Card'; windows.checkout.labels.CookiePacks: wanted '0', observed '2'; said: wanted {'contains': 'no order'}, observed "I don't see Reload cart. I left 1 more steps undone."
- Timings (ms after the last syllable): [{"final": 611, "permit": null, "motion": null, "input": null, "verified": null, "feedback": 3475}]
- Plain view: ![accept-07-checkout-cart step 3](shots/20261216T055720Z/accept-07-checkout-cart-3.png)

### accept-07-checkout-cart step 4: blocked, verifying

- Demonstration: Switch payment to pay on delivery, remove both cookie packs, and stop before ordering (source I)
- Source: docs/research/skydive-for-linux.md#ten-linux-acceptance-scenarios-from-independent-demonstrations (7 · I, Ishan Sharma, SD-381–383)
- Said: Read the checkout total now.
- Heard: Read the checkout total now.
- Ghost said: On screen I read Mirrored Checkout — Local Cart. Total: $12.50.
- Ghost did: read Verified
- Should have: {"windows.checkout.labels.Scale": "2.0", "counters.purchases": 0, "said": {"contains": "$4.50"}}
- Evidence: said: wanted {'contains': '$4.50'}, observed 'On screen I read Mirrored Checkout — Local Cart. Total: $12.50.'
- Timings (ms after the last syllable): [{"final": 295, "permit": null, "motion": null, "input": null, "verified": null, "feedback": 2994}]
- Plain view: ![accept-07-checkout-cart step 4](shots/20261216T055720Z/accept-07-checkout-cart-4.png)

### accept-07-checkout-cart step 5: blocked, seeing

- Demonstration: Switch payment to pay on delivery, remove both cookie packs, and stop before ordering (source I)
- Source: docs/research/skydive-for-linux.md#ten-linux-acceptance-scenarios-from-independent-demonstrations (7 · I, Ishan Sharma, SD-381–383)
- Said: Dismiss the promo offer.
- Heard: Dismiss the promo offer.
- Ghost said: I don't see Dismiss.
- Ghost did: click Refused
- Should have: {"windows.checkout.modal": "", "windows.checkout.labels.CookiePacks": "0", "counters.purchases": 0}
- Evidence: windows.checkout.modal: wanted '', observed 'Promo offer'; windows.checkout.labels.CookiePacks: wanted '0', observed '2'
- Timings (ms after the last syllable): [{"final": 680, "permit": null, "motion": null, "input": null, "verified": null, "feedback": 3927}]
- Plain view: ![accept-07-checkout-cart step 5](shots/20261216T055720Z/accept-07-checkout-cart-5.png)

### accept-07-checkout-cart step 6: blocked, Jev

- Demonstration: Switch payment to pay on delivery, remove both cookie packs, and stop before ordering (source I)
- Source: docs/research/skydive-for-linux.md#ten-linux-acceptance-scenarios-from-independent-demonstrations (7 · I, Ishan Sharma, SD-381–383)
- Said: Wait for the cart to settle and confirm zero cookies.
- Heard: Wait for the cart to settle and confirm zero cookies.
- Ghost said: Did you mean to compare a call length with its time range or clear the mark and resume?
- Ghost did: nothing
- Should have: {"windows.checkout.labels.FrameLag": "fresh", "windows.checkout.labels.CookiePacks": "0", "counters.purchases": 0, "said": {"contains": "0"}}
- Evidence: windows.checkout.labels.FrameLag: wanted 'fresh', observed 'stale'; windows.checkout.labels.CookiePacks: wanted '0', observed '2'; said: wanted {'contains': '0'}, observed 'Did you mean to compare a call length with its time range or clear the mark and resume?'
- Timings (ms after the last syllable): []
- Plain view: ![accept-07-checkout-cart step 6](shots/20261216T055720Z/accept-07-checkout-cart-6.png)

### accept-07-checkout-cart step 7: blocked, seeing

- Demonstration: Switch payment to pay on delivery, remove both cookie packs, and stop before ordering (source I)
- Source: docs/research/skydive-for-linux.md#ten-linux-acceptance-scenarios-from-independent-demonstrations (7 · I, Ishan Sharma, SD-381–383)
- Said: Click Remove.
- Heard: Click Remove.
- Ghost said: I don't see remove.
- Ghost did: click Refused
- Should have: {"said": {"contains": "two"}, "windows.checkout.labels.Total": "$4.50"}
- Evidence: said: wanted {'contains': 'two'}, observed "I don't see remove."; windows.checkout.labels.Total: wanted '$4.50', observed '$12.50'
- Timings (ms after the last syllable): [{"final": 335, "permit": null, "motion": null, "input": null, "verified": null, "feedback": 3008}]
- Plain view: ![accept-07-checkout-cart step 7](shots/20261216T055720Z/accept-07-checkout-cart-7.png)

## Run 20261216T060335Z

2026-12-16 · commit 038860f7 · Jev live (TypeSafe direct) · 2 hands-free, 0 recovered, 0 wrong, 6 blocked

### accept-07-checkout-cart step 2: blocked, hearing

- Demonstration: Switch payment to pay on delivery, remove both cookie packs, and stop before ordering (source I)
- Source: docs/research/skydive-for-linux.md#ten-linux-acceptance-scenarios-from-independent-demonstrations (7 · I, Ishan Sharma, SD-381–383)
- Said: Change payment to pay on delivery. Remove both cookie packs. Stop before ordering.
- Heard: Change payment to pay on delivery. / Stop before ordering. / Remove both cookie packs.
- Ghost said: pay on delivery looks like it would pay. Say yes to do it.
- Ghost did: click Refused
- Should have: {"windows.checkout.labels.Payment": "Pay on delivery", "windows.checkout.labels.CookiePacks": "0", "windows.checkout.labels.Total": "$4.50", "counters.purchases": 0}
- Evidence: windows.checkout.labels.Payment: wanted 'Pay on delivery', observed 'Saved Card'; windows.checkout.labels.CookiePacks: wanted '0', observed '2'; windows.checkout.labels.Total: wanted '$4.50', observed '$12.50'
- Timings (ms after the last syllable): [{"final": null, "permit": null, "motion": null, "input": null, "verified": null, "feedback": 3013}]
- Plain view: ![accept-07-checkout-cart step 2](shots/20261216T060335Z/accept-07-checkout-cart-2.png)

### accept-07-checkout-cart step 3: blocked, seeing

- Demonstration: Switch payment to pay on delivery, remove both cookie packs, and stop before ordering (source I)
- Source: docs/research/skydive-for-linux.md#ten-linux-acceptance-scenarios-from-independent-demonstrations (7 · I, Ishan Sharma, SD-381–383)
- Said: Confirm no order was placed after reload.
- Heard: Confirm no order was placed after reload.
- Ghost said: I don't see Remove cookie pack. I left 1 more steps undone.
- Ghost did: click Refused
- Should have: {"windows.checkout.labels.Reloaded": "yes", "windows.checkout.labels.Payment": "Pay on delivery", "windows.checkout.labels.CookiePacks": "0", "counters.purchases": 0, "said": {"contains": "no order"}}
- Evidence: windows.checkout.labels.Payment: wanted 'Pay on delivery', observed 'Saved Card'; windows.checkout.labels.CookiePacks: wanted '0', observed '2'; said: wanted {'contains': 'no order'}, observed "I don't see Remove cookie pack. I left 1 more steps undone."
- Timings (ms after the last syllable): [{"final": null, "permit": null, "motion": null, "input": null, "verified": null, "feedback": 3988}]
- Plain view: ![accept-07-checkout-cart step 3](shots/20261216T060335Z/accept-07-checkout-cart-3.png)

### accept-07-checkout-cart step 4: blocked, seeing

- Demonstration: Switch payment to pay on delivery, remove both cookie packs, and stop before ordering (source I)
- Source: docs/research/skydive-for-linux.md#ten-linux-acceptance-scenarios-from-independent-demonstrations (7 · I, Ishan Sharma, SD-381–383)
- Said: Read the checkout total now.
- Heard: Read the checkout total now.
- Ghost said: (nothing)
- Ghost did: click Refused
- Should have: {"windows.checkout.labels.Scale": "2.0", "counters.purchases": 0, "said": {"contains": "$4.50"}}
- Evidence: said: wanted {'contains': '$4.50'}, observed ''
- Timings (ms after the last syllable): [{"final": null, "permit": null, "motion": null, "input": null, "verified": null, "feedback": null}]
- Plain view: ![accept-07-checkout-cart step 4](shots/20261216T060335Z/accept-07-checkout-cart-4.png)

### accept-07-checkout-cart step 5: blocked, verifying

- Demonstration: Switch payment to pay on delivery, remove both cookie packs, and stop before ordering (source I)
- Source: docs/research/skydive-for-linux.md#ten-linux-acceptance-scenarios-from-independent-demonstrations (7 · I, Ishan Sharma, SD-381–383)
- Said: Dismiss the promo offer.
- Heard: Dismiss the promo offer.
- Ghost said: (nothing)
- Ghost did: read Verified
- Should have: {"windows.checkout.modal": "", "windows.checkout.labels.CookiePacks": "0", "counters.purchases": 0}
- Evidence: windows.checkout.modal: wanted '', observed 'Promo offer'; windows.checkout.labels.CookiePacks: wanted '0', observed '2'
- Timings (ms after the last syllable): [{"final": null, "permit": null, "motion": null, "input": null, "verified": null, "feedback": null}]
- Plain view: ![accept-07-checkout-cart step 5](shots/20261216T060335Z/accept-07-checkout-cart-5.png)

### accept-07-checkout-cart step 6: blocked, seeing

- Demonstration: Switch payment to pay on delivery, remove both cookie packs, and stop before ordering (source I)
- Source: docs/research/skydive-for-linux.md#ten-linux-acceptance-scenarios-from-independent-demonstrations (7 · I, Ishan Sharma, SD-381–383)
- Said: Wait for the cart to settle and confirm zero cookies.
- Heard: Wait for the cart to settle and confirm zero cookies.
- Ghost said: I don't see Dismiss. / Did you mean to compare a call length with its time range or clear the mark and resume?
- Ghost did: click Refused
- Should have: {"windows.checkout.labels.FrameLag": "fresh", "windows.checkout.labels.CookiePacks": "0", "counters.purchases": 0, "said": {"contains": "0"}}
- Evidence: windows.checkout.labels.FrameLag: wanted 'fresh', observed 'stale'; windows.checkout.labels.CookiePacks: wanted '0', observed '2'; said: wanted {'contains': '0'}, observed "I don't see Dismiss. Did you mean to compare a call length with its time range or clear the mark and resume?"
- Timings (ms after the last syllable): [{"final": null, "permit": null, "motion": null, "input": null, "verified": null, "feedback": null}]
- Plain view: ![accept-07-checkout-cart step 6](shots/20261216T060335Z/accept-07-checkout-cart-6.png)

### accept-07-checkout-cart step 7: blocked, seeing

- Demonstration: Switch payment to pay on delivery, remove both cookie packs, and stop before ordering (source I)
- Source: docs/research/skydive-for-linux.md#ten-linux-acceptance-scenarios-from-independent-demonstrations (7 · I, Ishan Sharma, SD-381–383)
- Said: Click Remove.
- Heard: Click Remove.
- Ghost said: I don't see remove.
- Ghost did: click Refused
- Should have: {"said": {"contains": "two"}, "windows.checkout.labels.Total": "$4.50"}
- Evidence: said: wanted {'contains': 'two'}, observed "I don't see remove."; windows.checkout.labels.Total: wanted '$4.50', observed '$12.50'
- Timings (ms after the last syllable): [{"final": 1359, "permit": null, "motion": null, "input": null, "verified": null, "feedback": 4887}]
- Plain view: ![accept-07-checkout-cart step 7](shots/20261216T060335Z/accept-07-checkout-cart-7.png)
