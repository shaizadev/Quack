"""Generate Quack mascot SVGs from one set of parts so every pose shares
proportions, line weight and colour. Run: python3 brand/tools/make_mascot.py"""
from pathlib import Path

C = dict(ink="#3A2622", body="#FFD43B", shade="#F2B70F", light="#FFF0A0",
         bill="#FF8A1F", billLow="#DE6410", blush="#FF8FA0", bow="#7D93D6",
         bowKnot="#6A80C4", board="#E58F6E", paper="#FFFDF6", clip="#C9BFB7",
         line="#EADFD6", check="#3AA76D", cross="#E8604F")
OUT = Path(__file__).resolve().parents[1] / "mascot"
S = 'stroke="{ink}" stroke-width="6" stroke-linejoin="round" stroke-linecap="round"'.format(**C)

def eyes(kind):
    k = kind
    if k == "open":
        return ('<g stroke="none"><ellipse cx="356" cy="182" rx="10" ry="12.5" fill="{ink}"/><circle cx="359" cy="177" r="3.8" fill="#fff"/>'
                '<ellipse cx="444" cy="182" rx="10" ry="12.5" fill="{ink}"/><circle cx="447" cy="177" r="3.8" fill="#fff"/></g>').format(**C)
    if k == "wink":
        return ('<path d="M344 184q12-12 24 0" fill="none"/><g stroke="none"><ellipse cx="444" cy="182" rx="10" ry="12.5" fill="{ink}"/>'
                '<circle cx="447" cy="177" r="3.8" fill="#fff"/></g>').format(**C)
    if k == "happy":
        return '<path d="M344 186q12-14 24 0M432 186q12-14 24 0" fill="none"/>'
    if k == "sleep":
        return '<path d="M344 180q12 10 24 0M432 180q12 10 24 0" fill="none"/>'
    if k == "worried":
        return ('<g stroke="none"><ellipse cx="356" cy="186" rx="9" ry="11" fill="{ink}"/><circle cx="358" cy="182" r="3.4" fill="#fff"/>'
                '<ellipse cx="444" cy="186" rx="9" ry="11" fill="{ink}"/><circle cx="446" cy="182" r="3.4" fill="#fff"/></g>'
                '<path d="M338 152l28 8M462 152l-28 8" stroke-width="5" fill="none"/>').format(**C)
    if k == "think":
        return ('<g stroke="none"><ellipse cx="362" cy="176" rx="10" ry="12.5" fill="{ink}"/><circle cx="365" cy="171" r="3.8" fill="#fff"/>'
                '<ellipse cx="450" cy="176" rx="10" ry="12.5" fill="{ink}"/><circle cx="453" cy="171" r="3.8" fill="#fff"/></g>').format(**C)
    raise ValueError(k)

def head(eye="open", extra=""):
    return f'''<g id="head">
  <path d="M390 70C378 44 400 36 408 58C414 40 436 46 422 70" fill="{C["body"]}"/>
  <circle cx="400" cy="172" r="108" fill="{C["body"]}"/>
  <g clip-path="url(#cHead)" stroke="none"><circle cx="470" cy="210" r="96" fill="{C["shade"]}"/><circle cx="420" cy="188" r="104" fill="{C["body"]}"/><ellipse cx="370" cy="100" rx="34" ry="16" fill="{C["light"]}" opacity=".8"/></g>
  <circle cx="400" cy="172" r="108" fill="none"/>
  <g stroke="none"><ellipse cx="328" cy="214" rx="17" ry="10" fill="{C["blush"]}" opacity=".8"/><ellipse cx="472" cy="214" rx="17" ry="10" fill="{C["blush"]}" opacity=".8"/></g>
  {eyes(eye)}
  <g fill="none" stroke-width="7"><circle cx="354" cy="180" r="36"/><circle cx="446" cy="180" r="36"/><path d="M390 176q10-8 20 0M318 176L296 168M482 176L504 168"/></g>
  <g fill="none" stroke="#fff" stroke-width="5" opacity=".9"><path d="M330 166a26 26 0 0 1 16-18"/><path d="M422 166a26 26 0 0 1 16-18"/></g>
  <path d="M382 222C390 240 410 240 418 222" fill="{C["billLow"]}"/>
  <path d="M366 212C364 196 436 196 434 212C432 226 416 230 400 230C384 230 368 226 366 212Z" fill="{C["bill"]}"/>
  <path d="M378 206q10-4 20-2" stroke="#fff" stroke-width="4" fill="none" opacity=".75"/>
  <g stroke="none" fill="{C["ink"]}"><circle cx="392" cy="210" r="2.4"/><circle cx="408" cy="210" r="2.4"/></g>
  {extra}
</g>'''

BODY = f'''<path d="M490 300C522 282 548 300 536 326C528 342 504 340 494 328" fill="{C["body"]}"/>
<g id="body">
  <path d="M296 304C292 232 340 206 400 206C460 206 508 232 504 304C502 362 462 394 400 394C338 394 298 362 296 304Z" fill="{C["body"]}"/>
  <g clip-path="url(#cBody)" stroke="none"><ellipse cx="470" cy="330" rx="70" ry="110" fill="{C["shade"]}"/></g>
  <path d="M296 304C292 232 340 206 400 206C460 206 508 232 504 304C502 362 462 394 400 394C338 394 298 362 296 304Z" fill="none"/>
  <path id="wing" d="M304 280C276 292 274 334 300 348C312 352 320 340 318 326" fill="{C["body"]}"/>
  <path d="M400 284L362 266C354 278 354 298 362 308Z" fill="{C["bow"]}"/><path d="M400 284L438 266C446 278 446 298 438 308Z" fill="{C["bow"]}"/><circle cx="400" cy="287" r="11" fill="{C["bowKnot"]}"/>
</g>'''

def clipboard(ticks=2):
    marks = "".join(f'<path d="M26 {45+28*i}l4 5 8-10" stroke="{C["check"]}"/>' for i in range(ticks))
    return f'''<g id="clip" transform="translate(436 262) rotate(9)">
  <rect width="112" height="136" rx="14" fill="{C["board"]}"/>
  <rect x="12" y="22" width="88" height="104" rx="8" fill="{C["paper"]}" stroke-width="4"/>
  <rect x="34" y="-10" width="44" height="24" rx="8" fill="{C["clip"]}" stroke-width="5"/>
  <g stroke-width="4" fill="none"><rect x="22" y="36" width="18" height="18" rx="5"/><rect x="22" y="64" width="18" height="18" rx="5"/><rect x="22" y="92" width="18" height="18" rx="5"/>{marks}</g>
  <g stroke="none" fill="{C["line"]}"><rect x="48" y="41" width="40" height="8" rx="4"/><rect x="48" y="69" width="32" height="8" rx="4"/><rect x="48" y="97" width="36" height="8" rx="4"/></g>
  <path d="M-8 74C-24 80 -22 104 -4 106C8 106 12 94 8 84" fill="{C["body"]}"/>
</g>'''

DEFS = ('<defs><clipPath id="cHead"><circle cx="400" cy="172" r="108"/></clipPath>'
        '<clipPath id="cBody"><path d="M296 304C292 232 340 206 400 206C460 206 508 232 504 304C502 362 462 394 400 394C338 394 298 362 296 304Z"/></clipPath></defs>')

def doc(view, inner, title):
    return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="{view}" role="img" aria-label="{title}"><title>{title}</title>{DEFS}<g {S}>{inner}</g></svg>\n'

FULL = "262 26 420 380"
FACE = "264 22 280 270"
extras = {
  "worried": f'<path d="M500 120c8 14 10 24 2 28s-14-6-2-28z" fill="#A3D4F3" stroke-width="4"/>',
  "sleep": f'<g stroke="none" fill="{C["ink"]}" font-family="Fredoka, sans-serif" font-weight="600"><text x="488" y="96" font-size="34">z</text><text x="508" y="66" font-size="24">z</text></g>',
  "think": f'<g fill="{C["paper"]}" stroke-width="4"><circle cx="498" cy="86" r="8"/><circle cx="514" cy="62" r="12"/></g>',
  "happy": f'<path d="M500 90l5 12 12 5-12 5-5 12-5-12-12-5 12-5z" fill="#FFD23F" stroke-width="4"/>',
}
poses = {
  "quack-hero": (FULL, BODY + head("open") + clipboard(2), "Quack holding a test checklist"),
  "quack-wink": (FULL, BODY + head("wink") + clipboard(3), "Quack winking"),
}
faces = {"open": "Quack face", "wink": "Quack face winking", "happy": "Quack happy, all passed",
         "worried": "Quack worried, a test failed", "think": "Quack thinking, tests running", "sleep": "Quack asleep, session paused"}
OUT.mkdir(parents=True, exist_ok=True)
for name, (view, inner, title) in poses.items():
    (OUT / f"{name}.svg").write_text(doc(view, inner, title))
for k, title in faces.items():
    (OUT / f"face-{k}.svg").write_text(doc(FACE, head(k, extras.get(k, "")), title))
print("wrote", sorted(p.name for p in OUT.glob("*.svg")))

# Peeking from the right screen edge: head tilted in, clipped at the edge, two wing tips gripping it.
EDGE = 452
def peek(eye, extra=""):
    look = '<g transform="translate(-9 2)">' + eyes(eye) + '</g>' if eye in ("open", "think", "worried") else eyes(eye)
    h = head(eye, extra).replace(eyes(eye), look, 1)
    tips = (f'<path d="M{EDGE+8} 252c-22-6-36 6-30 20 5 11 22 11 30 4" fill="{C["body"]}"/>'
            f'<path d="M{EDGE+8} 84c-20-8-34 2-30 16 4 11 20 12 30 6" fill="{C["body"]}"/>')
    return (f'<clipPath id="cEdge"><rect x="0" y="0" width="{EDGE}" height="600"/></clipPath>'
            f'<g clip-path="url(#cEdge)"><g transform="rotate(-12 {EDGE} 172) translate(-14 6)">{h}</g></g>{tips}')
PEEK = "272 20 180 292"
for k in ["open", "think", "happy", "worried", "sleep", "wink"]:
    (OUT / f"peek-{k}.svg").write_text(doc(PEEK, peek(k), f"Quack peeking from the screen edge, {faces[k].split(', ',1)[-1] if ', ' in faces[k] else 'idle'}"))
print("peek ok")
