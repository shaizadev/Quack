# DockDuck

The minimized overlay: Quack peeking in from the screen edge.

- Docked, Quack peeks: the peek-<state> art sits flush against the screen edge (its right side is the edge), head tilted in, wing tips gripping the edge. Docked on the left, the same art is mirrored; never redrawn.
- The face shows state: open idle, think while tests run, happy when everything passed, worried after a new failure, sleep after 5 minutes idle (unless the sheet is finished and all passed), wink for 2 seconds after results are written.
- The done/total badge sits on the visible side at the bottom.
- Hover: Quack slides out to the full face-<state> in about 180ms, and slides back 400ms after the pointer leaves. Click restores the overlay. Drag moves it and it snaps to the nearest left or right edge.
- Reduced motion: swap between peek and full face without sliding.
