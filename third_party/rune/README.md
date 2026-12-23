# Patched Rune snapshot

This directory carries the minimal runtime source for Rune commit
`a62478cae0c205a4cf28b81a6b234e56e10c5cb6`, used through the root workspace's
`[patch."https://github.com/anomalyco/rune"]` entry.

The only behavioral delta is in inspect live recording:

- recorder-owned frame captures remain pending render work, so recording keeps
  producing frames;
- recorder-owned captures no longer count as application work in
  `wait { idle: true }`, so a slow software renderer cannot keep the recorder's
  15 FPS tick perpetually overlapping itself and making an otherwise idle app
  report `idle: false`.

Application `Tx::capture_frame*`, inspect `snap`, and all other work still keep
the window non-idle. Upstream examples and test-only `*_tests.rs` files are not
vendored; all sibling Rune crates stay pinned to the upstream revision.
