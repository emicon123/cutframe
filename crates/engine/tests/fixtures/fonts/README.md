# Test fonts

Small OFL-1.1 subsets for the text golden tests (ADR-0009 §8): the tests build their font library
from the bundled `fonts/` plus these files, never from system fonts, so the goldens do not change
with the installed Windows fonts. Each font's licence is the `OFL-*.txt` file next to it.

| File | Covers | Source |
|---|---|---|
| `NotoSansCJKsc-subset.otf` | 你好世界中文字 こんにちは カタカナ 안녕하세요 | `notofonts/noto-cjk`, `Sans/OTF/SimplifiedChinese/NotoSansCJKsc-Regular.otf` |
| `NotoSansArabic-subset.ttf` | مرحبا بالعالم ١٢٣ (with joining forms) | `notofonts/notofonts.github.io`, `fonts/NotoSansArabic/unhinted/ttf/` |
| `NotoSansHebrew-Regular.ttf` | Hebrew (whole font, not subset) | `notofonts/notofonts.github.io`, `fonts/NotoSansHebrew/unhinted/ttf/` |
| `NotoColorEmoji-subset.ttf` | 😀 👋 🎉 (CBDT colour bitmaps) | `googlefonts/noto-emoji` tag `v2.051`, `fonts/NotoColorEmoji.ttf` |

Subsets were made with fontTools 4.69 (`pip install fonttools`):

```sh
pyftsubset NotoSansCJKsc-Regular.otf --text="你好世界中文字こんにちはカタカナ안녕하세요" \
  --layout-features='*' --output-file=NotoSansCJKsc-subset.otf
pyftsubset NotoSansArabic-Regular.ttf --text="مرحبا بالعالم ١٢٣" \
  --layout-features='*' --output-file=NotoSansArabic-subset.ttf
pyftsubset NotoColorEmoji.ttf --text="😀👋🎉" --layout-features='*' \
  --output-file=NotoColorEmoji-subset.ttf
```

A golden that needs more characters needs a new subset with them added to `--text`.
