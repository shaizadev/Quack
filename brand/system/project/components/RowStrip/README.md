# RowStrip

One numbered cell per row, filled by its result.

- 30×26, radius-cell, stroke-control outline.
- Fill: pass, fail, blocked, skip with white numbers; empty rows white with panel-ink numbers.
- The current row gets a duck-yellow ring and an outline ring outside it.
- Status is never colour alone: the hover text says the row ID and result.
- Past a few hundred rows, render only the visible lines.
