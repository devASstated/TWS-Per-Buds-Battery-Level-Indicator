#!/usr/bin/env python3
"""
Build a tiny icon font holding just the left/right earbud glyphs.

Instead of patching the whole Nerd Font (which trips FontForge's name/codepoint
validation on the font's own quirky glyphs), this makes a small standalone font
with only the two earbuds. Waybar then uses font fallback: the earbud codepoints
resolve from this font, everything else from your normal Nerd Font.

Usage:
    python3 make_budbar_icons.py <earbud-left.svg> <earbud-right.svg> <out.ttf>

Needs: fontforge with Python support (Arch: `sudo pacman -S fontforge`).
"""
import sys
import fontforge

LEFT_CP = 0x100000   # Plane-16 PUA: cannot collide with any Nerd Font glyph
RIGHT_CP = 0x100001
FAMILY = "Budbar Icons"

def add(font, cp, name, svg):
    g = font.createChar(cp, name)
    g.importOutlines(svg)     # scales the 24x24 SVG into the em, flips y
    g.removeOverlap()
    g.correctDirection()
    g.round()
    xmin, _, xmax, _ = g.boundingBox()
    g.width = font.em
    pad = round((font.em - (xmax - xmin)) / 2)
    g.left_side_bearing = pad
    g.right_side_bearing = pad

def main():
    if len(sys.argv) != 4:
        print(__doc__)
        sys.exit(1)
    left_svg, right_svg, out = sys.argv[1:]
    f = fontforge.font()
    f.em = 1000
    f.familyname = FAMILY
    f.fontname = FAMILY.replace(" ", "") + "-Regular"
    f.fullname = FAMILY + " Regular"
    f.encoding = "UnicodeFull"
    add(f, LEFT_CP, "earbudleft", left_svg)
    add(f, RIGHT_CP, "earbudright", right_svg)
    f.generate(out)
    print(f"wrote {out}")
    print(f"  family: {FAMILY}")
    print(f"  left  glyph: U+{LEFT_CP:06X}  (Rust: \\u{{{LEFT_CP:x}}})")
    print(f"  right glyph: U+{RIGHT_CP:06X}  (Rust: \\u{{{RIGHT_CP:x}}})")

if __name__ == "__main__":
    main()
