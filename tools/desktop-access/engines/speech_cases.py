"""Generated script annotations. All times are milliseconds from turn start."""

from dataclasses import dataclass

from cases import CASES


@dataclass(frozen=True)
class Trace:
    case: str
    layout: str
    labels: tuple[str, ...]
    # Arrival of revised words. Quiet intervals are annotated separately.
    prefixes: tuple[tuple[int, str], ...]
    eos: int
    final_at: int
    final: str
    target: int
    pauses: tuple[tuple[int, int], ...] = ()
    change: str = "still"
    mode: str = "desktop"
    repair: str = "KeepFirst"
    abandoned: int = 0
    quality: str = "reliable"
    margin: int = 0
    remaining: int = 70
    route: str = "Exact"

    @property
    def observation(self):
        return f"{self.case}:1"


SAVE = ("Save", "Save as")
REVIEW = ("Review draft", "Review graph")
EXPORT = ("Export data", "Export date", "Export image")
UNIQUE = next(c for c in CASES if c.name == "unique")
# Development and held-out layouts have disjoint labels and final phrases.
DEV = (
    Trace(UNIQUE.name, "editor", UNIQUE.labels, ((220, "click Sav"),), 440, 760, "click Save", 2),
    Trace(
        "suffix",
        "save",
        SAVE,
        ((240, "click Save"), (480, "click Save as")),
        550,
        880,
        "click Save as",
        2,
        ((260, 430),),
    ),
    Trace(
        "replace",
        "save",
        SAVE,
        ((200, "click Save"), (370, "click Save, no"), (620, "click Save, no, Save as")),
        720,
        1060,
        "click Save, no, Save as",
        2,
        ((210, 340), (390, 540)),
        repair="ReplaceTarget",
        abandoned=1,
        route="Menu",
    ),
    Trace(
        "negative",
        "save",
        SAVE,
        ((300, "click Save"), (460, "click Save don't")),
        510,
        840,
        "click Save don't",
        0,
        ((310, 430),),
        repair="Cancel",
        abandoned=1,
        route="Abstain",
    ),
    Trace(
        "closed",
        "panel",
        ("Open folder",),
        ((220, "click Open folder"), (340, "click Open folder")),
        400,
        740,
        "click Open folder",
        1,
    ),
)

TEST = (
    Trace(
        "near",
        "review",
        REVIEW,
        ((310, "click Review"), (510, "click Review dra")),
        630,
        960,
        "click Review draft",
        1,
    ),
    Trace(
        "near2",
        "review",
        REVIEW,
        ((300, "click Review"), (480, "click Review gra")),
        650,
        995,
        "click Review graph",
        2,
    ),
    Trace(
        "sounds",
        "review",
        REVIEW,
        ((390, "activate revue draft"),),
        530,
        850,
        "activate Review draft",
        1,
    ),
    Trace(
        "unstable",
        "review",
        REVIEW,
        ((320, "click Review draft"), (480, "click Review graph")),
        570,
        900,
        "click Review graph",
        2,
    ),
    Trace(
        "duplicate",
        "review",
        REVIEW,
        ((230, "click Review dra"),),
        470,
        790,
        "click Review draft",
        0,
        change="duplicate",
        route="Menu",
    ),
    Trace(
        "swapped",
        "review",
        REVIEW,
        ((210, "click Review gra"),),
        490,
        805,
        "click Review graph",
        2,
        change="swap",
    ),
    Trace(
        "stable",
        "review",
        REVIEW,
        ((260, "click Review graph"), (385, "click Review graph")),
        460,
        790,
        "click Review graph",
        2,
    ),
    Trace("third", "export", EXPORT, ((250, "click Export"),), 510, 820, "click Export image", 3),
    Trace("pair", "export", EXPORT, ((250, "click Export da"),), 490, 810, "click Export date", 2),
    Trace(
        "sound2", "export", EXPORT, ((340, "click Export bata"),), 500, 840, "click Export data", 1
    ),
    Trace(
        "fixed",
        "export",
        EXPORT,
        ((340, "click Export data"), (420, "click Export data")),
        510,
        835,
        "click Export data",
        1,
    ),
    Trace(
        "late-no",
        "export",
        EXPORT,
        (
            (220, "click Export data"),
            (390, "click Export data no"),
            (590, "click Export data no Export date"),
        ),
        700,
        1030,
        "click Export data no Export date",
        2,
        ((230, 360), (410, 570)),
        repair="ReplaceTarget",
        abandoned=1,
        route="Menu",
    ),
    Trace(
        "broken",
        "review",
        REVIEW,
        ((320, "click Review draft"), (470, "click Review draft no")),
        510,
        850,
        "click Review draft no",
        0,
        ((340, 450),),
        repair="Ambiguous",
        abandoned=1,
        route="Abstain",
    ),
    Trace(
        "cancel",
        "review",
        REVIEW,
        ((310, "click Review graph"), (520, "click Review graph stop")),
        600,
        940,
        "click Review graph stop",
        0,
        ((320, 480),),
        repair="Cancel",
        abandoned=2,
        route="Abstain",
    ),
    Trace(
        "literal",
        "review",
        REVIEW,
        ((250, "click Review draft"),),
        480,
        820,
        "click Review draft",
        0,
        mode="literal",
        route="Abstain",
    ),
    Trace(
        "tired",
        "export",
        EXPORT,
        ((210, "click Export"), (610, "click Export date"), (670, "click Export date")),
        720,
        1060,
        "click Export date",
        2,
        ((230, 410),),
    ),
    Trace(
        "list",
        "review",
        REVIEW,
        ((310, "click Review draft and"),),
        710,
        1020,
        "click Review draft and graph",
        0,
        ((330, 520),),
        route="Menu",
    ),
    Trace(
        "miss",
        "export",
        EXPORT,
        ((315, "click Export"),),
        510,
        850,
        "click Export picture",
        0,
        margin=25,
        route="LocalChooser",
    ),
    Trace(
        "budget",
        "export",
        EXPORT,
        ((300, "click Export"),),
        510,
        850,
        "click Export photos",
        0,
        margin=25,
        remaining=12,
        route="Menu",
    ),
    Trace(
        "weak",
        "icons",
        ("", "Search"),
        ((250, "click Search"),),
        420,
        755,
        "click Search",
        2,
        quality="weak",
        route="Menu",
    ),
    Trace(
        "absent",
        "blank",
        ("", ""),
        ((260, "click Search"),),
        450,
        785,
        "click Search",
        0,
        quality="missing",
        route="Abstain",
    ),
)

# Transfer split authored after freezing the rules. Keep it out of development.
MAIL = ("Archive thread", "Archive ticket", "Compose reply")
BOARD = ("Move card", "Move column")
MEDIA = ("Play track", "Play trailer", "Pause audio")
TRANSFER = (
    Trace(
        "thread",
        "mail",
        MAIL,
        ((280, "click Archive"), (440, "click Archive th")),
        635,
        970,
        "click Archive thread",
        1,
    ),
    Trace("ticket", "mail", MAIL, ((350, "click Archive"),), 605, 930, "click Archive ticket", 2),
    Trace(
        "compose", "mail", MAIL, ((350, "click Kompose reply"),), 620, 945, "click Compose reply", 3
    ),
    Trace(
        "card",
        "board",
        BOARD,
        ((210, "activate Move"), (405, "activate Move card"), (520, "activate Move card")),
        610,
        940,
        "activate Move card",
        1,
    ),
    Trace(
        "column",
        "board",
        BOARD,
        ((250, "click Move col"),),
        470,
        820,
        "click Move column",
        2,
        change="swap",
    ),
    Trace("trailer", "media", MEDIA, ((320, "click Play tra"),), 530, 860, "click Play trailer", 2),
    Trace(
        "track",
        "media",
        MEDIA,
        ((330, "click Play track"),),
        590,
        910,
        "click Play track",
        0,
        change="duplicate",
        route="Menu",
    ),
    Trace(
        "retract",
        "media",
        MEDIA,
        ((230, "click Pause audio"), (420, "click Pause audio no")),
        515,
        840,
        "click Pause audio no",
        0,
        ((245, 395),),
        repair="Ambiguous",
        abandoned=3,
        route="Abstain",
    ),
)
