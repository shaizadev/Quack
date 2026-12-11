"""Generate the Quack mascot and logo SVGs from one set of parts (brand bible,
brand/proposal/index.html): rounded-square body, glasses whose four corners move
per mood, ink bow tie, wings that only move and turn.
Run: python3 brand/tools/make_mascot.py"""
from math import hypot
from pathlib import Path

C = dict(duck="#FFC72C", duck2="#F0A90F", bill="#F2711C", bill2="#D2551A",
         frame="#181617", knot="#3A3634", shadow="#D6D4D2", white="#FFFFFF")
ROOT = Path(__file__).resolve().parents[1]
OUT, LOGO = ROOT / "mascot", ROOT / "logo"

MOODS = {"open": "idle", "think": "running", "happy": "all passed",
         "worried": "a test failed", "sleep": "paused", "wink": "results written"}

# Each lens is four corners [tl, tr, br, bl], drawn with rounded corners. Left lens; the inner edge is x=196.
B = [(98, 152), (196, 152), (196, 244), (98, 244)]
LENS_L = {
    "open": B, "wink": B,
    "think": [(98, 184), (196, 166), (196, 240), (98, 240)],
    "happy": [(98, 184), (196, 184), (196, 244), (98, 244)],
    "worried": [(98, 188), (196, 142), (196, 240), (98, 232)],
    "sleep": [(98, 194), (196, 194), (196, 238), (98, 238)],
}
LENS_R = {
    "think": [(204, 152), (302, 152), (302, 244), (204, 244)],
    "wink": [(204, 194), (302, 190), (302, 236), (204, 236)],
}


def mirror(p):
    return [(400 - p[1][0], p[1][1]), (400 - p[0][0], p[0][1]), (400 - p[3][0], p[3][1]), (400 - p[2][0], p[2][1])]


def f(v):
    return f"{v:.1f}".rstrip("0").rstrip(".")


def rpath(pts, r):
    d = ""
    for i, P in enumerate(pts):
        A, Cn = pts[i - 1], pts[(i + 1) % len(pts)]
        ta = min(r / hypot(A[0] - P[0], A[1] - P[1]), .48)
        tc = min(r / hypot(Cn[0] - P[0], Cn[1] - P[1]), .48)
        s = (P[0] + (A[0] - P[0]) * ta, P[1] + (A[1] - P[1]) * ta)
        e = (P[0] + (Cn[0] - P[0]) * tc, P[1] + (Cn[1] - P[1]) * tc)
        d += f"{'L' if i else 'M'}{f(s[0])} {f(s[1])}Q{P[0]} {P[1]} {f(e[0])} {f(e[1])}"
    return d + "Z"


def eye(p, mood, left):
    xs = [q[0] for q in p]
    cx = (min(xs) + max(xs)) / 2 + (5 if left else -5)
    top, bot = max(p[0][1], p[1][1]), min(p[2][1], p[3][1])
    cy = (top + bot) / 2 + 3
    k = f'stroke="{C["frame"]}" stroke-width="8" stroke-linecap="round" fill="none"'
    if mood == "happy":
        return f'<path d="M{f(cx-15)} {f(cy+6)}q15-20 30 0" {k}/>'
    if mood == "sleep":
        return f'<path d="M{f(cx-15)} {f(cy-3)}q15 13 30 0" {k}/>'
    if mood == "wink" and not left:
        return f'<path d="M{f(cx-15)} {f(cy)}h30" {k}/>'
    r = min(27, (bot - top) / 2 - 7) * (.8 if mood == "worried" else 1)
    dx, dy = ((-4 if left else -8), -6) if mood == "think" else (0, 0)
    x, y = cx + dx, cy + dy
    return (f'<circle cx="{f(x)}" cy="{f(y)}" r="{f(r)}" fill="{C["frame"]}"/>'
            f'<circle cx="{f(x+r*.38)}" cy="{f(y-r*.38)}" r="{f(r*.32)}" fill="#fff"/>')


def wing(cx, cy, rot=0, rx=24, ry=42):
    return f'<ellipse cx="{cx}" cy="{cy}" rx="{rx}" ry="{ry}" transform="rotate({rot} {cx} {cy})" fill="{C["duck2"]}"/>'


def star(x, y, r):
    return f'<path d="M{x} {y-r}Q{x} {y} {x+r} {y}Q{x} {y} {x} {y+r}Q{x} {y} {x-r} {y}Q{x} {y} {x} {y-r}Z" fill="{C["duck2"]}"/>'


def zed(x, y, s):
    # A "z" as a stroke, so rendering needs no font.
    return f'<path d="M{x} {y-s}h{s*.8}l{-s*.8} {s}h{s*.8}" fill="none" stroke="{C["frame"]}" stroke-width="{f(s*.22)}" stroke-linecap="round" stroke-linejoin="round"/>'


POSES = {
    "open": dict(back=wing(112, 258) + wing(288, 258)),
    "think": dict(body="rotate(-4 200 340)", back=wing(112, 258), front=wing(240, 278, -62, 18, 30),
                  extra=f'<g fill="{C["frame"]}"><circle cx="300" cy="134" r="5"/><circle cx="316" cy="116" r="7"/><circle cx="336" cy="96" r="9"/></g>'),
    "happy": dict(body="translate(0 -12)", shadow=88, back=wing(78, 214, -58) + wing(322, 214, 58),
                  extra=star(66, 128, 14) + star(336, 140, 11) + star(318, 96, 8)),
    "worried": dict(front=wing(96, 204, 14, 20, 38) + wing(304, 204, -14, 20, 38),
                    extra=f'<path d="M322 128q12 18 0 24q-12-6 0-24z" fill="#fff" stroke="{C["frame"]}" stroke-width="4" stroke-linejoin="round"/>'),
    "sleep": dict(body="rotate(6 200 340)", back=wing(116, 264, 8) + wing(284, 264, -8), extra=zed(296, 116, 24) + zed(322, 86, 17)),
    "wink": dict(back=wing(288, 258) + wing(74, 226, -64), extra=star(60, 170, 10)),
}


def duck(mood, floor=True, extras=True):
    po = POSES[mood]
    pl = LENS_L[mood]
    pr = LENS_R.get(mood) or mirror(pl)
    bridge = min(pl[1][1], pr[0][1]) + 30
    shadow = f'<ellipse cx="200" cy="352" rx="{po.get("shadow", 108)}" ry="12" fill="{C["shadow"]}"/>' if floor else ""
    return f'''{shadow}<g transform="{po.get("body", "")}">{po.get("back", "")}
<rect x="150" y="326" width="42" height="20" rx="10" fill="{C["bill"]}"/><rect x="208" y="326" width="42" height="20" rx="10" fill="{C["bill"]}"/>
<path d="M196 130c-8-22 8-30 16-18" fill="none" stroke="{C["duck"]}" stroke-width="12" stroke-linecap="round"/>
<rect x="110" y="122" width="180" height="210" rx="68" fill="{C["duck"]}"/>
<g fill="#fff" fill-opacity=".55" stroke="{C["frame"]}" stroke-width="9" stroke-linejoin="round"><path d="{rpath(pl, 30)}"/><path d="{rpath(pr, 30)}"/></g>
<path d="M196 {bridge}q4-5 8 0" fill="none" stroke="{C["frame"]}" stroke-width="7" stroke-linecap="round"/>
{eye(pl, mood, True)}{eye(pr, mood, False)}
<rect x="176" y="228" width="48" height="22" rx="11" fill="{C["bill"]}"/><rect x="186" y="243" width="28" height="14" rx="7" fill="{C["bill2"]}"/>
<g fill="{C["frame"]}" stroke="{C["frame"]}" stroke-width="6" stroke-linejoin="round"><path d="M200 290L166 276v28z"/><path d="M200 290L234 276v28z"/></g>
<rect x="190" y="281" width="20" height="18" rx="6" fill="{C["knot"]}"/>
{po.get("front", "")}</g>{po.get("extra", "") if extras else ""}'''


def doc(view, inner, title):
    return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="{view}" role="img" aria-label="{title}"><title>{title}</title>{inner}</svg>\n'


# Peeking in from the right screen edge: tilted in, clipped at the edge, a wing tip gripping it.
EDGE = 252
PEEK = "70 66 182 293"


def peek(mood):
    tip = (f'<ellipse cx="{EDGE}" cy="232" rx="14" ry="24" fill="{C["duck2"]}"/>')
    return (f'<defs><clipPath id="edge"><rect x="0" y="0" width="{EDGE}" height="600"/></clipPath></defs>'
            f'<g clip-path="url(#edge)"><g transform="rotate(-12 {EDGE} 230) translate(-22 4)">{duck(mood, floor=False, extras=False)}</g></g>{tip}')


def mark():
    ink = C["frame"]
    return ('<rect width="100" height="100" rx="30" fill="#FFC72C"/>'
            f'<g fill="#fff" fill-opacity=".55" stroke="{ink}" stroke-width="5"><rect x="11" y="28" width="36" height="34" rx="11"/><rect x="53" y="28" width="36" height="34" rx="11"/></g>'
            f'<path d="M47 40q3-3 6 0" fill="none" stroke="{ink}" stroke-width="4" stroke-linecap="round"/>'
            f'<circle cx="31" cy="46" r="10.5" fill="{ink}"/><circle cx="69" cy="46" r="10.5" fill="{ink}"/>'
            '<circle cx="35" cy="42" r="3.4" fill="#fff"/><circle cx="73" cy="42" r="3.4" fill="#fff"/>'
            '<rect x="39" y="58" width="22" height="11" rx="5.5" fill="#F2711C"/><rect x="43.5" y="65" width="13" height="7" rx="3.5" fill="#D2551A"/>')


FACE = "40 66 320 304"
OUT.mkdir(parents=True, exist_ok=True)
for k, what in MOODS.items():
    (OUT / f"face-{k}.svg").write_text(doc(FACE, duck(k), f"Quack, {what}"))
    (OUT / f"peek-{k}.svg").write_text(doc(PEEK, peek(k), f"Quack peeking from the screen edge, {what}"))
(OUT / "quack-hero.svg").write_text(doc(FACE, duck("open"), "Quack"))
(OUT / "quack-wink.svg").write_text(doc(FACE, duck("wink"), "Quack winking"))
(LOGO / "quack-mark.svg").write_text(doc("0 0 100 100", mark(), "Quack"))
print("wrote", sorted(p.name for p in OUT.glob("*.svg")), "and logo/quack-mark.svg")
