# Third-party material

Everything the app draws (icons, quest markers, bevels, frames, the
parchment) is drawn in code. No third-party images, textures, icons or
logos ship with it. The only bundled third-party files are fonts, all under
the SIL Open Font License 1.1 (OFL), each with its license file next to it
in `crates/app/assets/fonts/`.

| Font | Files | Used for | Source | License |
| --- | --- | --- | --- | --- |
| Inter | `Inter-Regular/SemiBold/Bold.ttf` | Classic UI text | https://github.com/rsms/inter | OFL 1.1, `OFL-Inter.txt` |
| JetBrains Mono | `JetBrainsMono-Regular/Bold.ttf` | Classic numbers, times, shortcuts | https://github.com/JetBrains/JetBrainsMono | OFL 1.1, `OFL-JetBrainsMono.txt` |
| Alegreya | `Alegreya-Regular/SemiBold/Bold.ttf` | Quest look: body text and numbers | https://github.com/huertatipografica/Alegreya (static Latin builds from Fontsource) | OFL 1.1, `OFL-Alegreya.txt` |
| Cinzel | `Cinzel-SemiBold/Bold.ttf` | Quest look: page titles and banners | https://github.com/NDISCOVER/Cinzel (static Latin builds from Fontsource) | OFL 1.1, `OFL-Cinzel.txt` |

The OFL allows bundling and redistribution with software; the fonts are not
sold on their own and keep their names and license files.
