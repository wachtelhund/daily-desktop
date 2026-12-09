# Quest window colours (v0.9.1)

The title plate, footer bar, buttons and close X of the Quest look, sampled
from a private reference screenshot (397 x 491 px; not in the repo). Values
are medians or single-column profiles over the given pixel areas (x, y in the
reference). The surfaces (parchment, frame, scrollbar, text) are daily-ui's table.

| Token (`theme::quest_style::sampled`) | Hex | Sampled at |
|---|---|---|
| `PLATE` (title plate, upper half) | #262423 | x 90-105 and 275-320, y 30-40 |
| `PLATE_LOW` (title plate, lower half) | #2e2b29 | x 100, y 35-37 |
| `PLATE_RIM_LIGHT` (plate top rim) | #adaaa5 | x 100, y 27 |
| `PLATE_RIM` (plate lower rim) | #949694 | x 100, y 46 |
| `OUTLINE` (black outline) | #080808 | x 100, y 28-29 |
| `OUTLINE_RED` (edge of red plates) | #080000 | x 30-330, y 443 |
| `TITLE` (title text) | #f0f0f0 | brightest median, x 120-260, y 28-44 |
| `FOOTER` (footer bar) | #343029 | x 110-260, y 425-440 (median) |
| `FOOTER_LOW` (footer bar, lower half) | #2b2721 | derived: `FOOTER` darkened for the bevel |
| `RIM_LIGHT` / `RIM_DARK` (button metal rim) | #737173 / #424142 | x 24-330, y 426 and 444 |
| `BUTTON_LIGHT` (button top line) | #730400 | x 30-88, y 429 |
| `BUTTON` (button body, upper) | #650305 | x 30-88, y 433-436 |
| `BUTTON_DEEP` (button body, lower) | #5a0000 | x 30-330, y 437-441 |
| `BUTTON_LOW` (button bottom line) | #390000 | x 30-330, y 442 |
| `BUTTON_TEXT` (button label) | #ebb601 | gold-pixel median, x 30-90, y 424-442 |
| `TEXT_SHADOW` (label shadow, X outline) | #120000 | chosen, not sampled: a near-black red under the gold |
| `CLOSE` (close plate) | #420000 | x 333, y 31-41 |
| `CLOSE_X` (close X) | #d6b621 | x 338-341, y 37 |

Contrast (tests in `ui/quest_window.rs`): button text on `BUTTON` and
`BUTTON_DEEP` >= 4.5:1; `TITLE` on `PLATE` >= 7:1; `CLOSE_X` on `CLOSE`
>= 4.5:1. All pass at the sampled values, so none were nudged.
