# Bundled fonts

Fonts that ship with Cutframe (ADR-0009 §4, design `docs/design/text.md` §11 step 4). They are
Tauri resources (`fonts/` in the installed tree) and the base of every `FontLibrary`, so a title
always has a font even on a machine without the system fonts. `Noto Sans` is the default family
of new titles (`app_core::text::DEFAULT_FONT_FAMILY`).

Only static TTFs under the SIL Open Font License 1.1 (or Apache-2.0) are allowed here, each family
in its own folder with its licence text (`OFL.txt`) beside the font files. The engine test
`bundled_fonts_load_and_cover_polish` checks that every file loads, has a licence beside it and
covers `ąćęłńóśźżĄĆĘŁŃÓŚŹŻ`.

| Folder | Faces | Licence | Source (downloaded 2026-11-29) |
|---|---|---|---|
| `NotoSans/` | Regular, Italic, Bold, Bold Italic | OFL-1.1 | `notofonts/notofonts.github.io`, `fonts/NotoSans/unhinted/ttf/` (licence: `notofonts/latin-greek-cyrillic`) |
| `Montserrat/` | Regular, Bold, Black | OFL-1.1 | `JulietaUla/Montserrat`, `fonts/ttf/` |
| `BebasNeue/` | Regular | OFL-1.1 | `google/fonts`, `ofl/bebasneue/` |
| `Anton/` | Regular | OFL-1.1 | `google/fonts`, `ofl/anton/` |
| `Lobster/` | Regular | OFL-1.1 (Reserved Font Name "Lobster": never modify or subset this file) | `google/fonts`, `ofl/lobster/` |

The files are unmodified. To update one, download the new release from the same source, replace
the file and its `OFL.txt`, and run `cargo test -p engine --test text`.
