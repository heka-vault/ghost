"""Build aliases before recognition. Only synthetic candidate IDs can come back."""

from collections import defaultdict

from cases import BUTTONS


def prepare(case, hints=None):
    aliases = defaultdict(set)
    for key, label in case.candidates().items():
        name = (label or (hints or {}).get(key, "")).casefold()
        if not name:
            continue
        aliases[name].add(key)
        # Offer a side only for horizontally separated options.
        left, _, right, _ = BUTTONS[key]
        others = [box for k, box in BUTTONS.items() if k != key]
        if all(right <= box[0] for box in others):
            aliases[f"{name} on the left"].add(key)
        if all(left >= box[2] for box in others):
            aliases[f"{name} on the right"].add(key)
    return {name: next(iter(ids)) for name, ids in aliases.items() if len(ids) == 1}


def resolve(index, reference):
    return index.get(reference.casefold(), "none")
