# Writes assets/fonts/: Inter for the UI and JetBrains Mono for code (UI-05),
# both SIL OFL 1.1, cut to what the app draws.
#
# Left out on purpose: emoji (the system's emoji font draws those, O-09),
# hints (GPUI does not use them) and the features that swap typed characters
# for others ("->" as an arrow, "!=" as one sign).
#
# Needs fonttools and the unpacked releases Inter 4.1
# (https://github.com/rsms/inter/releases/tag/v4.1) and JetBrains Mono 2.304
# (https://github.com/JetBrains/JetBrainsMono/releases/tag/v2.304).
# Run: python3 -I app/owncord-ui/assets/make-fonts.py <inter folder> <jetbrains folder>
import shutil
import sys
from pathlib import Path

from fontTools import subset
from fontTools.ttLib import TTFont

INTER, MONO = map(Path, sys.argv[1:3])
OUT = Path(__file__).resolve().parent / "fonts"

# Signs inside the symbol blocks that people read as emoji.
EMOJI = {
    0x231A, 0x231B, 0x2328, 0x23CF, 0x24C2, 0x25AA, 0x25AB, 0x25B6, 0x25C0,
    *range(0x23E9, 0x23F4), *range(0x23F8, 0x23FB), *range(0x25FB, 0x25FF),
    *range(0x2600, 0x27C0), *range(0x2B00, 0x2C00), *range(0x1F000, 0x1FB00),
} - {0x2713, 0x2717}

FACES = [
    (INTER / "extras/ttf", "Inter", ["Regular", "Medium", "SemiBold", "Bold", "Italic", "BoldItalic"]),
    (MONO / "fonts/ttf", "JetBrainsMono", ["Regular", "Bold", "Italic", "BoldItalic"]),
]

for folder, family, styles in FACES:
    for style in styles:
        name = f"{family}-{style}.ttf"
        font = TTFont(folder / name)
        options = subset.Options()
        options.hinting = False
        options.layout_features = ["ccmp", "locl", "mark", "mkmk", "kern"]
        options.name_IDs = [0, 1, 2, 3, 4, 5, 6, 13, 14, 16, 17]
        options.notdef_outline = True
        options.drop_tables += ["DSIG", "meta"]
        cut = subset.Subsetter(options)
        cut.populate(unicodes=set(font.getBestCmap()) - EMOJI)
        cut.subset(font)
        font.save(OUT / name)

shutil.copy(INTER / "LICENSE.txt", OUT / "Inter-OFL.txt")
shutil.copy(MONO / "OFL.txt", OUT / "JetBrainsMono-OFL.txt")
