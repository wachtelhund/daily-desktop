#!/usr/bin/env bash
# Calm check (v0.5.2, COMMON.md "Theme: calm"): nothing glows, grows, lifts or
# moves on hover or press, and nothing is drawn with a gradient.
#
# iced has no CSS, so this is a source scan of the Rust UI (comments ignored):
#   1. no `Shadow { .. }` literal and no `blur_radius` anywhere: every style
#      returns `Shadow::default()`;
#   2. no gradients (`Gradient::`, `Background::Gradient`), except in
#      theme/quest_style.rs (v0.9.0, Hampus: the opt-in Quest look's
#      bevelled buttons; Classic stays flat);
#   3. none of the removed hover/press knobs (`hover_glow`, `HOVER_LIFT`,
#      `CARD_LIFT`, `PRESS_SCALE`, `press_scale`);
#   4. ui/press.rs (hover/press feedback) has no transform, scale, translate,
#      lift, shadow or glow;
#   5. any fn that handles a Hovered / Pressed status (or `hovered`) applies no
#      scale / translate / Transformation and sets no shadow other than
#      `Shadow::default()`;
#   6. (v0.8.0) no `shadow:` field set to anything but `Shadow::default()`
#      (a hover glow drawn by a custom widget's quad, e.g. under a card);
#   7. (v0.8.0) no iced `float` in the UI: it draws in the overlay layer, above
#      open panels; moving content uses ui/shift.rs (drawn in place).
# One exception (v0.8.3, Hampus): the rarity aura behind the Ongoing cards.
# Rules 1 and 6 allow blurred light (shadow) quads only in ui/aura.rs; rule 5
# still applies there (no hover glow), and nothing else is exempt.
# And, should CSS ever appear: no box-shadow and no transform: scale/translate
# inside a :hover or :active rule.
#
# Usage: scripts/check-calm.sh [root]    (default: the repo)
#        scripts/check-calm.sh --self-test
set -euo pipefail

self_test() {
  local t
  t="$(mktemp -d)"
  trap 'rm -rf "$t"' RETURN
  mkdir -p "$t/crates/app/src/ui" "$t/web"
  # A clean tree passes.
  cat >"$t/crates/app/src/ui/ok.rs" <<'RS'
// A comment may say Shadow { blur_radius } and scale on hover.
pub fn button(_: &Theme, s: Status) -> Style {
    let bg = match s { Status::Hovered => HOVER, _ => BASE };
    Style { background: bg, shadow: Shadow::default(), ..Default::default() }
}
RS
  # The rarity aura, in ui/aura.rs only, is allowed.
  cat >"$t/crates/app/src/ui/aura.rs" <<'RS'
pub fn light(c: Color, b: f32) -> Quad {
    Quad { shadow: Shadow { color: c, offset: Vector::ZERO, blur_radius: b }, ..Quad::default() }
}
RS
  (cd "$t" && git init -q && git add -A) >/dev/null
  "$0" "$t" >/dev/null || { echo "self-test: clean tree failed" >&2; return 1; }
  # Each bad sample alone must fail.
  local bad=(
    'pub fn a(_: &T, s: Status) -> S { S { shadow: Shadow { blur_radius: 8.0, ..Shadow::default() }, ..d() } }'
    'pub fn b() -> Background { Background::Gradient(g) }'
    'pub fn c(s: Status) -> T { match s { Status::Pressed => Transformation::scale(0.97), _ => id() } }'
    'pub fn d(hovered: bool) -> S { if hovered { s.shadow = glow(); } s }'
    'pub fn e() -> Color { theme::hover_glow() }'
    'pub fn f(h: f32) -> Quad { Quad { shadow: glow_under(h), ..Quad::default() } }'
    'pub fn g(el: E) -> E { float(el).translate(|_, _| v).into() }'
    'pub fn aura_light() -> Shadow { Shadow { blur_radius: 9.0, ..Shadow::default() } }'
  )
  local i=0 b
  for b in "${bad[@]}"; do
    i=$((i + 1))
    printf '%s\n' "$b" >"$t/crates/app/src/ui/bad.rs"
    (cd "$t" && git add -A) >/dev/null
    if "$0" "$t" >/dev/null 2>&1; then
      echo "self-test: bad sample $i passed" >&2
      return 1
    fi
  done
  rm "$t/crates/app/src/ui/bad.rs"
  printf 'pub fn lift() {}\n' >"$t/crates/app/src/ui/press.rs"
  (cd "$t" && git add -A) >/dev/null
  if "$0" "$t" >/dev/null 2>&1; then echo "self-test: press.rs lift passed" >&2; return 1; fi
  rm "$t/crates/app/src/ui/press.rs"
  # The aura may not react to hover.
  cat >>"$t/crates/app/src/ui/aura.rs" <<'RS'
pub fn glow_hovered(hovered: bool) -> Style { let mut s = d(); if hovered { s.shadow = g(); } s }
RS
  (cd "$t" && git add -A) >/dev/null
  if "$0" "$t" >/dev/null 2>&1; then echo "self-test: hover glow in aura.rs passed" >&2; return 1; fi
  rm "$t/crates/app/src/ui/aura.rs"
  # The Quest bevel: gradients in theme/quest_style.rs only.
  mkdir -p "$t/crates/app/src/theme"
  printf 'pub fn bevel() -> Background { Background::Gradient(g) }\n' >"$t/crates/app/src/theme/quest_style.rs"
  (cd "$t" && git add -A) >/dev/null
  "$0" "$t" >/dev/null || { echo "self-test: gradient in quest_style.rs failed" >&2; return 1; }
  printf 'pub fn h(s: Status) -> S { S { shadow: Shadow { blur_radius: 4.0, ..Shadow::default() }, ..d() } }\n' >>"$t/crates/app/src/theme/quest_style.rs"
  (cd "$t" && git add -A) >/dev/null
  if "$0" "$t" >/dev/null 2>&1; then echo "self-test: shadow in quest_style.rs passed" >&2; return 1; fi
  rm "$t/crates/app/src/theme/quest_style.rs"
  (cd "$t" && git add -A) >/dev/null
  printf '.card:hover {\n  box-shadow: 0 0 8px pink;\n}\n' >"$t/web/a.css"
  (cd "$t" && git add -A) >/dev/null
  if "$0" "$t" >/dev/null 2>&1; then echo "self-test: css hover shadow passed" >&2; return 1; fi
  printf '.card:hover { background: #222; }\n.b:active { transform: scale(0.98); }\n' >"$t/web/a.css"
  (cd "$t" && git add -A) >/dev/null
  if "$0" "$t" >/dev/null 2>&1; then echo "self-test: css active scale passed" >&2; return 1; fi
  echo "check-calm self-test: OK"
}

if [[ "${1:-}" == "--self-test" ]]; then
  self_test
  exit
fi

root="${1:-$(cd "$(dirname "$0")/.." && pwd)}"
cd "$root"
fail=0
report() {
  echo "check-calm: $1" >&2
  fail=1
}

# Tracked + new (not ignored) files, so a fresh file is checked before commit.
files() { git ls-files --cached --others --exclude-standard -- "$@" 2>/dev/null || true; }

rs_files="$(files '*.rs')"
if [[ -n "$rs_files" ]]; then
  # Code only: drop `//` comments (line and trailing).
  out="$(
    # shellcheck disable=SC2086
    awk '
      FNR == 1 { fn_name = "" }
      /^[ \t]*(pub(\([a-z]+\))? )?(const )?fn / {
        fn_name = $0
        sub(/^[ \t]*(pub(\([a-z]+\))? )?(const )?fn /, "", fn_name)
        sub(/[^a-z_0-9].*/, "", fn_name)
      }
      { line = $0; sub(/\/\/.*/, "", line)
        glow_ok = FILENAME ~ /(^|\/)ui\/aura\.rs$/
        grad_ok = FILENAME ~ /(^|\/)theme\/quest_style\.rs$/ }
      !glow_ok && (line ~ /Shadow[ \t]*\{/ || line ~ /blur_radius/) {
        print FILENAME ":" FNR ": shadow literal (styles return Shadow::default())"
      }
      !grad_ok && line ~ /Gradient::|Background::Gradient/ {
        print FILENAME ":" FNR ": gradient (flat colours only)"
      }
      line ~ /hover_glow|HOVER_LIFT|CARD_LIFT|PRESS_SCALE|press_scale/ {
        print FILENAME ":" FNR ": removed hover/press effect knob"
      }
      !glow_ok && line ~ /shadow[ \t]*:/ && line !~ /shadow[ \t]*:[ \t]*Shadow::default\(\)/ {
        print FILENAME ":" FNR ": shadow set to something other than Shadow::default() (a glow)"
      }
      line ~ /(^|[^a-z_.])float\(|widget::float/ {
        print FILENAME ":" FNR ": iced float draws above open panels (use ui/shift.rs)"
      }
      FILENAME ~ /ui\/press\.rs$/ {
        l = tolower(line)
        if (l ~ /transformation|\.scale\(|translate|lift|shadow|glow/)
          print FILENAME ":" FNR ": press.rs must not transform, lift, shadow or glow"
      }
    ' $rs_files
  )"
  [[ -n "$out" ]] && report "$out"

  # Per fn: Hovered/Pressed handling must not transform or set a real shadow.
  out="$(
    # shellcheck disable=SC2086
    awk '
      function flush() {
        if (hover && bad != "") print fname ":" fstart ": " bad
        hover = 0; bad = ""
      }
      FNR == 1 { flush() }
      /^[ \t]*(pub(\([a-z]+\))? )?(const )?fn / { flush(); fname = FILENAME; fstart = FNR }
      {
        line = $0; sub(/\/\/.*/, "", line)
        if (line ~ /Status::Hovered|Status::Pressed|[^_a-z]hovered[^_a-z]|is_hovered/) hover = 1
        if (line ~ /Transformation|\.scale\(|\.translate\(|lift/)
          bad = "hover/press code transforms (no scale/translate/lift)"
        if (line ~ /shadow[ \t]*(:|=[^=])/ && line !~ /Shadow::default\(\)/)
          bad = "hover/press code sets a shadow (use Shadow::default())"
      }
      END { flush() }
    ' $rs_files
  )"
  [[ -n "$out" ]] && report "$out"
fi

css_files="$(files '*.css' '*.scss' '*.less' '*.sass')"
if [[ -n "$css_files" ]]; then
  out="$(
    # shellcheck disable=SC2086
    awk '
      {
        line = $0
        if (line ~ /:(hover|active)[^{]*\{/) inrule = 1
        if (inrule) {
          l = tolower(line)
          if (l ~ /box-shadow[ \t]*:/ && l !~ /box-shadow[ \t]*:[ \t]*none/)
            print FILENAME ":" FNR ": box-shadow in a :hover/:active rule"
          if (l ~ /transform[ \t]*:.*(scale|translate)/)
            print FILENAME ":" FNR ": transform in a :hover/:active rule"
        }
        if (line ~ /\}/) inrule = 0
      }
    ' $css_files
  )"
  [[ -n "$out" ]] && report "$out"
fi

if [[ "$fail" -ne 0 ]]; then
  echo "check-calm: FAILED (see COMMON.md, Theme: calm)" >&2
  exit 1
fi
echo "check-calm: OK"
