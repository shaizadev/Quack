# Quack decision memo: build to the first QA team

2026-12-15. Office-hours session (gstack `office-hours`, startup mode) on "how do we scale this, or at least make it sellable". Customer names stay out of this file.

## Where Quack stands

- **Reality check:** no outside user yet; only the two builders have used it.
- **Status quo for the testers we picture:** a paid test-management tool (TestRail, Xray, Qase class: roughly $6 to $74 per seat per month).
- **The person who needs it most:** not named yet. That is the biggest gap.
- **Access:** the founders have QA colleagues at their workplace who can try it. This is the first user group.
- **Their setup (confirmed 2026-12-15):** Windows machines (macOS wanted too), test cases in Excel, tasks and bugs in OpenProject. They are exactly the spreadsheet segment.
- **The code is ahead of demand:** Rust core, overlay for Windows and Linux, native macOS app, sheet editor, projects, runs, CLI, Playwright runner, 27 mascot animations. Much of the newest code has never been used by hand.

## Premises (agreed)

1. Quack becomes a full test-management tool: it owns test cases. Its edge over TestRail and Qase is running the pass in a floating card beside the app under test, in native desktop apps.
2. The first segment is teams still on spreadsheets who are about to need a tool. They have no system of record to migrate from, and Quack reads their sheet on day one. TestRail and Xray users come later, through import.
3. Selling to a team needs shared storage, accounts and sync; today everything is local. That is the main build gap for "sellable", built after the first team uses the local version.
4. Scaling is not the question yet. Who pays, and for what, is.

## Landscape (three-layer synthesis)

- **Known:** crowded per-seat market; vendors all sell "leave spreadsheets, store your cases with us".
- **Current talk:** at least one vendor now advertises running tests without switching windows, so the switching pain is recognised. No direct tester complaints were found: a signal, not proof.
- **Candidate insight (unproven):** everyone competes to be where test cases are stored; nobody owns the moment a tester runs a pass beside the app. Quack can own that moment and still store cases. It holds only if real testers feel the switching pain.

## Paths considered

| Path | What | Effort | Verdict |
|---|---|---|---|
| A. Five testers, watched | Watch 5 spreadsheet-run testers do a real pass in Quack; fix blockers only | S | Recommended by office-hours |
| B. Team edition first | Accounts, cloud sync, shared workspaces, web view, billing | XL | Premature without users |
| C. Free app + priced pre-order | Signed free builds, community launch, paid team pre-order | M | Good after A |
| **Chosen: build to the first QA team** | Finish the product the in-house QAs need, then hand it to them | M | Founders' call |

Office-hours' position, recorded once: building before anyone uses it risks building the wrong thing. The local app already works; one in-house QA trying it during the build would steer it. The founders chose to build first; the guardrails below keep that build finite.

## Guardrails for "build first"

**Definition of done, as a test:** one in-house QA, on their own work machine, installs Quack from a single file, imports the sheet they used for their last real regression pass, runs that whole pass in the card beside the app, exports or writes back the results, and files at least one bug from a failed row, without a founder touching the keyboard.

**In scope** (only what that test needs):

1. Installers that work on the QAs' machines: Windows first (never run by hand yet), macOS second. Built and tested by CI on real Windows and macOS runners.
2. Import of their real Excel sheet and its result column, verified on a copy of it with fake data.
3. Results written back into their Excel file (or a dated copy of it), keeping its layout and formatting. Today Excel opens read-only and results go to CSV, which a QA team will not accept.
4. The card loop, polished: pick a result, move on, notes, undo, resume after closing.
5. Runs per release with a summary a QA lead can paste into a release thread.
6. Bug export for failed rows to OpenProject: a Bug work package with steps, expected, actual and notes, using their OpenProject URL and an API key kept in the OS keychain.
7. Shared storage the cheap way: the project folder (sheets plus `.quack/project.toml`) in a shared repo or drive. No accounts or cloud yet.
8. Hand-testing the unreviewed parts: setup flow, runs, dock dragging and snapping, Playwright runner.

**Out of scope until the test passes:** accounts, cloud sync, billing, web dashboard, TestRail/Xray import, more mascot animations, more Playwright features.

## Assignment

- **Date:** 2027-01-12 (four weeks).
- **Number:** 3 in-house QAs each run one real regression pass in Quack.

## Kill / continue

**CONTINUE** to the team edition (path B, priced) if, by 2027-01-31, at least 2 of those QAs run a second pass in Quack without being asked. **KILL the build-first approach** (stop adding features, switch to path A with outside testers) if, by 2027-01-31, fewer than 2 do.

## Expert words to use (pstack `reframe`)

- **Test execution** vs **test management**: Quack's edge is execution; management is table stakes.
- **System of record**: where cases live. For spreadsheet teams Quack becomes it; for TestRail teams it should not try to replace it at first.
- **Test run / test cycle**: one pass of a suite on one build. Quack's runs already match this.
- **Traceability**: linking requirements, cases, runs and defects. Leads buy this; testers feel the execution.
- **Context switching cost**: the pain Quack removes. Measure it in the first watched pass (minutes per case, before and after).

## Next skills

- `plan-ceo-review` (gstack) on the in-scope list, in selective-expansion mode, before building.
- `figure-it-out` (pstack) to run the build as verifiable units against the definition of done.
- `interrogate` (pstack) on the finished build before it goes to the QAs.
