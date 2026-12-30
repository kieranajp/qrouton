"""Space Grotesk Bold with every letter 2.5 percent of the text size closer."""

import sys

from fontTools.ttLib import TTFont

FAMILY = "Qrouton Grotesk"
STEP = 25
NAMES = {
    1: FAMILY,
    3: "2.000;QroutonGrotesk-Bold",
    4: f"{FAMILY} Bold",
    6: "QroutonGrotesk-Bold",
    10: "Space Grotesk Bold 2.000, modified for qrouton: each letter advances 25 units less.",
}


def letters(font):
    """Glyphs drawn for several letters at once, with how many letters each stands for."""
    counts = {}
    gsub = font["GSUB"].table
    lookups = {
        index
        for record in gsub.FeatureList.FeatureRecord
        if record.FeatureTag == "liga"
        for index in record.Feature.LookupListIndex
    }
    for index in lookups:
        for table in gsub.LookupList.Lookup[index].SubTable:
            table = getattr(table, "ExtSubTable", table)
            for ligatures in getattr(table, "ligatures", {}).values():
                for ligature in ligatures:
                    counts[ligature.LigGlyph] = len(ligature.Component) + 1
    return counts


def main(source, target):
    font = TTFont(source, recalcTimestamp=False)
    if font["head"].unitsPerEm != 1000:
        sys.exit("The step assumes 1,000 units to the em.")
    counts = letters(font)
    metrics = font["hmtx"].metrics
    for glyph, (advance, bearing) in metrics.items():
        if advance:
            metrics[glyph] = (advance - STEP * counts.get(glyph, 1), bearing)
    if "DSIG" in font:
        del font["DSIG"]
    for name, text in NAMES.items():
        font["name"].setName(text, name, 3, 1, 0x409)
    font.save(target)


main(*sys.argv[1:])
