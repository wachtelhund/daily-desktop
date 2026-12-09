# Third-party material

Quest! draws all its graphics itself (vector shapes and procedural drawing in iced). It ships no
third-party images, icons, textures or logos, and no assets, names or fonts from any game.

The only bundled third-party files are fonts under the **SIL Open Font License 1.1** (OFL). Each
font's full license text, with its copyright line and source, sits next to the font files in
`crates/app/assets/fonts/`. The OFL allows bundling the fonts with the app; the fonts may not be
sold on their own, and a modified font may not use its reserved name.

## Fonts

| Font | Used for | Files | License | Source |
|---|---|---|---|---|
| Inter | UI text (both themes) | `Inter-Regular.ttf`, `Inter-SemiBold.ttf`, `Inter-Bold.ttf` | OFL 1.1, `OFL-Inter.txt` | The Inter Project Authors |
| JetBrains Mono | Code and ids | `JetBrainsMono-Regular.ttf`, `JetBrainsMono-Bold.ttf` | OFL 1.1, `OFL-JetBrainsMono.txt` | The JetBrains Mono Project Authors |
| *(Quest theme headings: to be filled in when the font lands)* | Headings in the Quest theme | | OFL 1.1, `OFL-<name>.txt` | |
| *(Quest theme body, if not Inter)* | Body text in the Quest theme | | OFL 1.1, `OFL-<name>.txt` | |

## Adding a font

1. Use only fonts under the OFL 1.1 (or a more permissive license), from the font's own project
   or a trusted font library. Never a font taken from a game or another product.
2. Put the `.ttf` files and the full license text as `OFL-<name>.txt` in
   `crates/app/assets/fonts/`. Keep the license's copyright line and source as published.
3. Add a row to the table above: font, use, files, license file, authors.
4. Keep the font's reserved name only if the files are unmodified. A subset or other change
   needs a new name, as the OFL requires.
