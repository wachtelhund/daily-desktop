# Quest theme colours (v0.9.1)

Sampled from a private reference screenshot of a fantasy-game quest window
(397 x 491 px; not in this repository). Each value is the per-channel median
over a small patch; for text, only the patch's ink pixels (dark or bright,
see "filter"). Coordinates are `x0,y0 - x1,y1` in reference pixels. Tokens:
`theme::quest` and the Quest values of `theme::color` (crates/app/src/theme.rs).

## Sampled

| Name | Hex | Patch | Filter | Token |
| --- | --- | --- | --- | --- |
| Parchment centre | `#d6a465` | 150,200 - 230,215 | luminance > 150 | `quest::PARCHMENT`, `color::BG` |
| Parchment, deeper | `#cea168` | 120,245 - 280,252 | luminance > 150 | `quest::PARCHMENT_DEEP`, `color::BG_RAISED` |
| Parchment rim | `#845542` | 22,150 - 30,260 | luminance > 90 | `quest::PARCHMENT_EDGE`, `color::BORDER_HOVER` |
| Vignette rim | `#895642` | 20,95 - 30,400 | 90 < luminance < 140 | `quest::VIGNETTE` |
| Body text | `#2b2013` | 30,118 - 300,275 | luminance < 90 | `quest::INK`, `color::TEXT` |
| Heading (title) | `#48310e` | 28,96 - 170,113 | luminance < 90 | (see nudges) |
| Heading (section) | `#3a2a0c` | 28,280 - 190,298 | luminance < 90 | `quest::HEADING_DEEP` |
| Frame stone | `#2e2923` | 40,52 - 330,82 | all | `quest::STONE` |
| Frame bevel light | `#767770` | 75,24 - 330,27 | luminance > 110 | `quest::BEVEL_LIGHT` |
| Frame bevel dark | `#090c08` | 75,24 - 330,50 | luminance < 25 | `quest::BEVEL_DARK` |
| Title banner plate | `#292829` | 90,29 - 120,44 and 270,29 - 320,44 | all | `quest::BANNER` |
| Title banner text | `#f1f0f0` | 125,31 - 260,43 | luminance > 170 | `quest::BANNER_TEXT` |
| Close X plate | `#730000` | 334,31 - 350,45 | red | `quest::CLOSE`, `quest::RED_LIGHT` |
| Close X glyph | `#d6b610` | 334,31 - 350,45 | yellow | `quest::CLOSE_GLYPH`, `quest::GOLD_TRIM` |
| Button fill, top | `#5d0000` | 27,429 - 96,432 | red | `quest::RED`, `color::ACCENT` |
| Button fill, bottom | `#520000` | 27,440 - 96,443 | red | `quest::RED_DEEP` |
| Button text | `#ebb600` | 36,430 - 85,442 | yellow | `quest::GOLD`, `color::TEXT_ON_ACCENT` |
| Button border | `#000000` | 24,426 - 98,428 | luminance < 60 | `quest::BUTTON_EDGE` |
| Button bevel | `#737173` | 24,425 - 98,446 | grey, luminance > 110 | `quest::BUTTON_BEVEL` |
| Scrollbar track | `#000000` | 329,140 - 342,380 | all | `quest::SCROLL_TRACK` |
| Scrollbar thumb | `#525047` | 329,108 - 342,120 | all | `quest::SCROLL_THUMB` |
| Scrollbar thumb edge | `#0d0d0b` | 327,106 - 345,123 | luminance < 60 | `quest::SCROLL_EDGE` |

Not in the reference (kept from spec A): quest markers `#ffd100` (yellow),
`#1a1000` (outline), `#9d9d9d` (grey).

## Derived (not in the reference; made from the sampled values)

| Token | Hex | How |
| --- | --- | --- |
| `color::SURFACE` (cards) | `#dfb887` | parchment, 22 % toward white (cards draw it at 45 % over the texture) |
| `color::SURFACE_2` | `#dbaf77` | parchment, 12 % toward white |
| `color::SURFACE_HOVER` | `#d8a96e` | parchment, 6 % toward white |
| `color::SURFACE_ACTIVE` | `#d09f62` | parchment, 3 % toward black |
| `color::BORDER` | `#9a7648` | parchment, 35 % toward the body ink |
| `color::TEXT_MUTED` | `#36260f` | between the ink and the heading browns, AA everywhere |
| `color::TEXT_FAINT` | `#3f2c14` | as above, a little lighter (darkened in round 4: small text on the grain) |
| `color::TEXT_ON_ACCENT` on stone | `#1f1c18` | stone dark: the stone accent is the gold, so its text is dark |
| `color::OK` / `color::URGENT` | `#0a360b` / `#5a1800` | darkened state colours, AA on every Quest surface |
| `quest::STONE_LIGHT` | `#44403a` | stone, 30 % toward the bevel light (selected sidebar plate) |
| `quest::GOLD_TRIM_DARK` | `#6a5200` | button gold, 55 % toward black |
| Text field fill | `#e4c49b` | parchment, 35 % toward white |
| Parchment texture | | smooth base from the sampled centre with a lighter warm middle `#e6bf86` and blotches `#b88048`; a tiled grain overlay `#4a2c14`; burnt rim drawn from `#895642` to `#5a341f` |

## Nudges and choices

- Headings: `#481a08`. The v0.9.1 brief asks for dark red-brown headings;
  the sampled heading is brown (`#48310e`, 5.4:1). Shifted toward red and
  darkened until it is >= 4.5:1 on the darkest parchment the Activity panel
  draws (6.5:1 on the plain parchment).
- Scrollbar: the brief asks for a parchment track with a darker thumb; the
  reference has a black track. We follow the brief: track `#cea168`
  (parchment, deeper), thumb `#845542` (rim), 1 px dark borders. The sampled
  track and thumb stay available as `quest::SCROLL_*`.
- Contrast: body ink on the parchment 7.1:1 (sampled pair, no nudge needed);
  button text on the button fill 7.7:1 (top) and 8.3:1 (bottom).
