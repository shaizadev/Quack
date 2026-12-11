# Mascot

Quack, a round yellow duck in glasses. These SVGs are the source of the character: the site and docs load them. The apps draw the same duck live from `crates/quack-core/src/motion.rs`, which a test compares with these files. Nobody redraws Quack by hand.

Animations: every mood has its variants in `brand/tools/mascot_motion.js`, which writes `brand/mascot/motion.json`. Run it with node after a change; both apps pick it up at the next build.

- quack-hero: the full character holding the test clipboard. Marketing, empty states, onboarding.
- quack-wink: the same, winking with all boxes ticked. Success moments.
- face-open: idle. The default dock face.
- face-think: tests are running.
- face-happy: everything passed.
- face-worried: something failed since you last looked.
- face-sleep: session paused or idle for 5 minutes.
- face-wink: results written back.
- peek-open, peek-think, peek-happy, peek-worried, peek-sleep, peek-wink: the same states, peeking in from the right screen edge for the docked overlay. Mirror for the left edge.

Colours: duck, duck-shade, duck-light, bill, bill-deep, blush, bow, outline. Ink is outline brown (#3A2622), never black. Generated from brand/tools/make_mascot.py in the Quack repo.
