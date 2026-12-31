#!/usr/bin/env python3
"""Generate fonts whose digits differ in width, with and without `tnum`.

The feature also makes the colon wider, as in some fonts, which must not show.
"""
from pathlib import Path
from fontTools.feaLib.builder import addOpenTypeFeaturesFromString
from fontTools.fontBuilder import FontBuilder
from fontTools.pens.ttGlyphPen import TTGlyphPen

root = Path(__file__).resolve().parent
digits = ['zero', 'one', 'two', 'three', 'four', 'five', 'six', 'seven', 'eight', 'nine']
own = [620, 380, 560, 580, 600, 570, 590, 510, 600, 590]
other = {'.notdef': 500, 'space': 250, 'colon': 240, 'period': 230, 'A': 700, 'M': 860, 'P': 640}
cmap = {48 + index: name for index, name in enumerate(digits)}
cmap |= {32: 'space', 58: 'colon', 46: 'period', 65: 'A', 77: 'M', 80: 'P'}
KERN = '''
languagesystem DFLT dflt;
languagesystem latn dflt;
feature kern {
    pos one one -60; pos seven period -90; pos colon one -40; pos P seven -50; pos A one -70;
} kern;
'''
TABLES = 'feature tnum {' + ''.join(f'sub {name} by {name}.tf;' for name in [*digits, 'colon']) + '} tnum;'


def build(name, has_tables):
    widths = other | dict(zip(digits, own))
    if has_tables:
        widths |= {f'{digit}.tf': 600 for digit in digits} | {'colon.tf': 400}
    builder = FontBuilder(1000, isTTF=True)
    builder.setupGlyphOrder(list(widths))
    builder.setupCharacterMap(cmap)
    outlines = {}
    for glyph, width in widths.items():
        pen = TTGlyphPen(None)
        if glyph not in ('.notdef', 'space'):
            pen.moveTo((40, 0)); pen.lineTo((width - 40, 0)); pen.lineTo((width - 40, 700)); pen.lineTo((40, 700))
            pen.closePath()
        outlines[glyph] = pen.glyph()
    builder.setupGlyf(outlines)
    builder.setupHorizontalMetrics({glyph: (width, 40) for glyph, width in widths.items()})
    builder.setupHorizontalHeader(ascent=800, descent=-200)
    builder.setupNameTable({'familyName': name, 'styleName': 'Regular', 'fullName': name, 'psName': name})
    builder.setupOS2(sTypoAscender=800, sTypoDescender=-200, usWinAscent=800, usWinDescent=200)
    builder.setupPost(); builder.setupMaxp()
    addOpenTypeFeaturesFromString(builder.font, KERN + (TABLES if has_tables else ''))
    builder.font['head'].created = builder.font['head'].modified = 3406620150
    builder.save(root / f'{name}.ttf')


build('digits', False)
build('digits-tabular', True)
