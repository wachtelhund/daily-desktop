# Third-party material

Quest! draws all its graphics itself in code (icons, quest markers, bevels, frames, the
parchment). It ships no third-party images, icons, textures or logos, and no assets, names or
fonts from any game.

The only bundled third-party files are fonts under the **SIL Open Font License 1.1** (OFL). Each
font's full license text, with its copyright line, sits next to the font files in
`crates/app/assets/fonts/`.

## Fonts

| Font | Files | Used for | Source | License |
| --- | --- | --- | --- | --- |
| Inter | `Inter-Regular/SemiBold/Bold.ttf` | Classic UI text | https://github.com/rsms/inter | OFL 1.1, `OFL-Inter.txt` |
| JetBrains Mono | `JetBrainsMono-Regular/Bold.ttf` | Classic numbers, times, shortcuts | https://github.com/JetBrains/JetBrainsMono | OFL 1.1, `OFL-JetBrainsMono.txt` |
| Alegreya | `Alegreya-Regular/Medium/SemiBold/Bold.ttf` | Quest look: body text (Medium) and numbers | https://github.com/huertatipografica/Alegreya (static Latin builds from Fontsource) | OFL 1.1, `OFL-Alegreya.txt` |
| Cinzel | `Cinzel-SemiBold/Bold.ttf` | Quest look: page titles and banners | https://github.com/NDISCOVER/Cinzel (static Latin builds from Fontsource) | OFL 1.1, `OFL-Cinzel.txt` |

The OFL allows bundling and redistribution with software. The fonts are not sold on their own,
and they keep their names and license files.

## Adding a font

1. Use only fonts under the OFL 1.1 (or a more permissive license), from the font's own project
   or a trusted font library. Never a font taken from a game or another product.
2. Put the `.ttf` files and the full license text as `OFL-<name>.txt` in
   `crates/app/assets/fonts/`. Keep the license's copyright line as published.
3. Add a row to the table above: font, files, use, source, license file.
4. Keep the font's reserved name only if the files are unmodified. A subset or other change
   needs a new name, as the OFL requires.
