# Media Downloader

Version 7 (`v7/`, Rust + egui) is the current app. Tests: `cargo test --locked` in `v7/`.

## UI and design

Every change to the look, wording or motion of a UI follows the design skills in `.claude/skills`
(from github.com/emilkowalski/skills, commit 82d613b, MIT). Read `emil-design-eng` first; for
motion also `review-animations/STANDARDS.md`. Check the finished UI against them before calling
it done.

The skills write their examples in CSS; v7 draws with egui, so carry over the rule, not the code.
