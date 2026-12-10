# Overlay

The overlay is Quack's main surface: a cream sticker panel that floats over the app under test.

- Width 400 to 440px. Padding space-4. Groups separated by space-3.
- Order, top to bottom: header, row strip, row ID and read-only details, editable fields in sheet order, actions, then any banner or run log.
- The panel is cream (panel) in both themes and keeps panel-ink text, because it sits on top of other apps.
- Outline stroke-panel in outline brown, radius-panel, shadow sticker-lg. No blur, no gradients.
- The header is the drag handle. Minimize turns it into the DockDuck.
