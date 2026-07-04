#!/usr/bin/env python3
"""
Patch two earbud glyphs (left / right) into a Nerd Font.

Adds the Material Symbols earbud-left / earbud-right SVGs at two Plane-16
private-use codepoints (chosen so they can't collide with any existing Nerd
Font glyph), and writes out a copy of the font under a distinct family name so
it lives alongside your normal font instead of fighting it in fontconfig.

Usage:
    python3 patch_earbuds.py <source-font.ttf> <earbud-left.svg> <earbud-right.svg> <out.ttf>

Needs: fontforge with Python support (Arch: `sudo pacman -S fontforge`).
"""
import sys
import fontforge

LEFT_CP = 0x100000
RIGHT_CP = 0x100001
NEW_FAMILY = "JetBrainsMono Nerd Font Buds"

def add_glyph(font, cp, svg):
    g = font.createChar(cp)
    g.clear()
    g.importOutlines(svg)        # scales the 24x24 SVG into the em and flips y
    g.removeOverlap()            # Material paths can self-overlap
    g.correctDirection()         # fix winding so the fill is solid
    g.round()
    # Symmetric side bearings inside one em so the next character never overlaps.
    xmin, _, xmax, _ = g.boundingBox()
    g.width = font.em
    pad = round((font.em - (xmax - xmin)) / 2)
    g.left_side_bearing = pad
    g.right_side_bearing = pad

def rename(font, new):
    font.familyname = new
    font.fontname = new.replace(" ", "") + "-Regular"
    font.fullname = new + " Regular"
    fixed = []
    for lang, key, val in font.sfnt_names:
        if key in ("Family", "Preferred Family"):
            val = new
        elif key in ("Fullname", "Compatible Full"):
            val = new + " Regular"
        elif key == "PostScriptName":
            val = new.replace(" ", "") + "-Regular"
        elif key == "UniqueID":
            val = new + " Regular"
        fixed.append((lang, key, val))
    font.sfnt_names = tuple(fixed)

def main():
    if len(sys.argv) != 5:
        print(__doc__)
        sys.exit(1)
    src, left_svg, right_svg, out = sys.argv[1:]
    f = fontforge.open(src)
    add_glyph(f, LEFT_CP, left_svg)
    add_glyph(f, RIGHT_CP, right_svg)
    rename(f, NEW_FAMILY)
    f.generate(out, flags=("opentype",))
    print(f"wrote {out}")
    print(f"  family: {NEW_FAMILY}")
    print(f"  left  glyph: U+{LEFT_CP:06X}  (Rust: \\u{{{LEFT_CP:x}}})")
    print(f"  right glyph: U+{RIGHT_CP:06X}  (Rust: \\u{{{RIGHT_CP:x}}})")

if __name__ == "__main__":
    main()
