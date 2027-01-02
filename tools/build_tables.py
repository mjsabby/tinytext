#!/usr/bin/env python3
"""Writes crates/tinytext-glyph/src/generated_tables.rs: how wide letters are, how they are kerned, and which characters make an emoji.

This is run by hand when a font or Unicode changes, and never as a part of a build.

    pip install fonttools uharfbuzz brotli skia-pathops
    python3 tools/build_tables.py --inter InterVariable.ttf --mono JetBrainsMono-Regular.ttf \\
        --emoji-test emoji-test.txt --emoji-data emoji-data.txt

Inter is from https://github.com/rsms/inter, JetBrains Mono from https://github.com/JetBrains/JetBrainsMono, and the two lists from
https://www.unicode.org/Public/emoji/latest/ and https://www.unicode.org/Public/UCD/latest/ucd/emoji/.

With `--fonts DIR` it also writes the fonts that were measured, which are what the letters have to be drawn with. They have the characters of the
tables and no others, each as .ttf and as .woff2:

- Inter, with weights from 400 to 600. Inter gets narrower as it gets larger, and a browser has it do so by itself. This one stays as it is.
- InterTnum, with only those characters that look different in columns of figures, and looking like that without being told to. Not everything that
  draws text can be told.
- JetBrainsMono.

Letters whose parts lie on top of each other are marked as such. What draws them has to take more care there, or the edges would be too dark where
two of them meet, and it can be about three times as fast with all others.

They are under the SIL Open Font License, as the fonts are that they were made from.
"""

import argparse
import io
import pathlib
import re
import unicodedata

import pathops
import uharfbuzz as hb
from fontTools import subset
from fontTools.pens.areaPen import AreaPen
from fontTools.pens.boundsPen import BoundsPen
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.ttLib import TTFont
from fontTools.ttLib.tables._g_l_y_f import OVERLAP_COMPOUND, flagOverlapSimple
from fontTools.varLib.instancer import instantiateVariableFont

# All widths are in these, whatever the font has.
UNITS_PER_EM = 2048
OPTICAL_SIZE = 14
WEIGHTS = (400, 600)
NOT_THERE = 0xFFFF
# Each letter is drawn on its own, so nothing may depend on the ones around it but kerning.
ALONE = {"calt": False, "clig": False, "liga": False}

VS16 = 0xFE0F
FIRST_PICTURE = 0x1F000

# Technical English. What neither font has is left out.
INVENTORY = [
    (0x20, 0x7E),  # ASCII
    (0xA0, 0xFF),  # Latin-1
    (0x131, 0x131), (0x152, 0x153), (0x160, 0x161), (0x178, 0x178), (0x17D, 0x17E), (0x192, 0x192),  # the rest of Windows-1252
    (0x391, 0x3A9), (0x3B1, 0x3C9),  # Greek
    (0x2002, 0x200A), (0x2010, 0x2015), (0x2018, 0x201E), (0x2020, 0x2022), (0x2026, 0x2026), (0x202F, 0x202F),
    (0x2030, 0x2030), (0x2032, 0x2033), (0x2039, 0x203A), (0x203C, 0x203C), (0x2044, 0x2044), (0x2049, 0x2049),
    (0x2070, 0x2071), (0x2074, 0x208E),  # superscripts and subscripts
    (0x20A0, 0x20C1),  # currencies
    (0x2113, 0x2113), (0x2116, 0x2116), (0x2122, 0x2122), (0x2126, 0x2126), (0x212E, 0x212E),
    (0x2150, 0x215E),  # fractions
    (0x2190, 0x21AA), (0x21D0, 0x21D5), (0x21E7, 0x21E7),  # arrows
    (0x2200, 0x2265), (0x2282, 0x228B), (0x2295, 0x2297), (0x22A2, 0x22A5), (0x22C5, 0x22C5),  # mathematics
    (0x2318, 0x2318), (0x2325, 0x2325), (0x2326, 0x232B), (0x23CE, 0x23CF),  # keys
    (0x2500, 0x259F),  # boxes and sparklines
    (0x25A0, 0x25FF), (0x2600, 0x2612), (0x2660, 0x2667), (0x26A0, 0x26A0), (0x2713, 0x2718), (0x2764, 0x2764),
    (0x27E8, 0x27E9), (0x2B06, 0x2B07), (0xFFFD, 0xFFFD),
]
# These are not in the tables. A letter with one of them that is not there as one character is left to what draws it.
MARKS = range(0x300, 0x370)

# Signs that neither font has, out of some that both have. Without these `☑` and `✔` would be emoji, with colours of their own, and `☐` would be from
# whatever font the platform finds. Two of them are one in the other.
SIGNS = {0x2610: "□", 0x2611: "□✓", 0x2612: "□✗", 0x2714: "✓", 0x2716: "✗", 0x2718: "✗"}


def saved(font, flavor=None):
    font.flavor = flavor
    file = io.BytesIO()
    font.save(file)
    return file.getvalue()


def reopened(font):
    """Some of what was changed in a font is only right once it has been written."""
    return TTFont(io.BytesIO(saved(font)))


def with_only(font, chars, features):
    options = subset.Options()
    options.layout_features = features
    options.name_IDs = ["*"]
    subsetter = subset.Subsetter(options)
    subsetter.populate(unicodes=chars)
    subsetter.subset(font)
    return reopened(font)


def add_signs(font):
    has, glyphs = font.getBestCmap(), font.getGlyphSet()

    def box(name):
        pen = BoundsPen(glyphs)
        glyphs[name].draw(pen)
        return pen.bounds

    for sign, parts in SIGNS.items():
        if sign in has:
            continue
        outer, *inner = [has[ord(part)] for part in parts]
        name = outer
        if inner:
            name, [inner] = f"uni{sign:04X}", inner
            (left, bottom, right, top), (x, y, end, above) = box(outer), box(inner)
            scale = 0.62 * min((right - left) / (end - x), (top - bottom) / (above - y))
            middle = [(left + right) / 2 - (x + end) / 2 * scale, (bottom + top) / 2 - (y + above) / 2 * scale]
            pen = TTGlyphPen(glyphs)
            pen.addComponent(outer, (1, 0, 0, 1, 0, 0))
            pen.addComponent(inner, (scale, 0, 0, scale, *map(round, middle)))
            font["glyf"][name] = pen.glyph()
            font["hmtx"][name] = font["hmtx"][outer]
            if "gvar" in font:
                # Its parts get bolder by themselves.
                font["gvar"].variations[name] = []
                widths = font["HVAR"].table.AdvWidthMap.mapping
                widths[name] = widths[outer]
        for table in font["cmap"].tables:
            if table.isUnicode():
                table.cmap[sign] = name
    return reopened(font)


def inter_from(path):
    wanted = [c for first, last in INVENTORY for c in range(first, last + 1)]
    font = with_only(reopened(TTFont(path)), [*wanted, *MARKS], ["kern", "mark", "tnum"])
    return add_signs(reopened(instantiateVariableFont(font, {"opsz": OPTICAL_SIZE, "wght": WEIGHTS})))


def mono_from(path):
    wanted = [c for first, last in INVENTORY for c in range(first, last + 1)]
    return add_signs(with_only(TTFont(path), [*wanted, *MARKS], ["mark"]))


def tabular_from(inter):
    """Inter with nothing but what looks different with `tnum`, and with that in its place."""
    font, tabular = reopened(inter), {}
    table = font["GSUB"].table
    for record in table.FeatureList.FeatureRecord:
        if record.FeatureTag == "tnum":
            for index in record.Feature.LookupListIndex:
                for lookup in table.LookupList.Lookup[index].SubTable:
                    tabular.update(getattr(lookup, "ExtSubTable", lookup).mapping)
    chars = {c: tabular[name] for c, name in font.getBestCmap().items() if name in tabular}
    for table in font["cmap"].tables:
        if table.isUnicode():
            table.cmap = dict(chars)
    for record in font["name"].names:
        if record.nameID in (1, 3, 4, 16):
            record.string = record.toUnicode().replace("Inter", "Inter Tnum", 1)
        elif record.nameID in (6, 25):
            record.string = record.toUnicode().replace("Inter", "InterTnum", 1)
    return with_only(font, list(chars), [])


def mark_overlaps(font, weights=()):
    """Marks letters that cover some places twice. If that is less than 1/4096 of the square of their size, no pixel is off by more than it may be."""
    least, count = font["head"].unitsPerEm ** 2 / 4096, 0
    for name in font.getGlyphOrder():
        glyph = font["glyf"][name]
        for weight in weights or (None,):
            glyphs, path = font.getGlyphSet(location=weight and {"wght": weight}), pathops.Path()
            glyphs[name].draw(path.getPen(glyphSet=glyphs))
            # This counts such places twice, and the area of the outline around everything once.
            twice = AreaPen(glyphs)
            glyphs[name].draw(twice)
            path.simplify(fix_winding=True)
            if abs(twice.value) - abs(path.area) > least:
                if glyph.isComposite():
                    glyph.components[0].flags |= OVERLAP_COMPOUND
                else:
                    glyph.flags[0] |= flagOverlapSimple
                count += 1
                break
    return count


class Face:
    """A font, and how it is at a weight."""

    def __init__(self, font, weight=None):
        self.font = font
        assert "glyf" in self.font, "there are no TrueType outlines"
        self.has = self.font.getBestCmap()
        self.shaper = hb.Font(hb.Face(saved(font)))
        if weight:
            self.shaper.set_variations({"wght": weight})

    def units(self, value):
        return round(value * UNITS_PER_EM / self.font["head"].unitsPerEm)

    def extent(self):
        return self.units(self.font["hhea"].ascent), self.units(-self.font["hhea"].descent)

    def shape(self, text, **features):
        """Which glyphs a text is made of, and how wide it is."""
        buffer = hb.Buffer()
        buffer.add_str(text)
        buffer.guess_segment_properties()
        hb.shape(self.shaper, buffer, {**ALONE, **features})
        return [info.codepoint for info in buffer.glyph_infos], sum(at.x_advance for at in buffer.glyph_positions)

    def width(self, text, **features):
        return self.shape(text, **features)[1]

    def widths(self, chars):
        return [self.units(self.width(c)) if ord(c) in self.has else NOT_THERE for c in chars]

    def tabular(self, chars):
        """How wide characters are that look different in columns, and 0 for all others."""
        found = []
        for c in chars:
            differs = ord(c) in self.has and self.shape(c)[0] != self.shape(c, tnum=True)[0]
            found.append(self.units(self.width(c, tnum=True)) if differs else 0)
        return found

    def is_blank(self, c):
        return ord(c) in self.has and self.font["glyf"][self.has[ord(c)]].numberOfContours == 0


def kerning(face, chars):
    """Classes of characters that are kerned alike on their left and on their right, and by how much each two of those are.

    Spaces are not kerned. A line is as wide as its words and the spaces between them then, which is how tinytext-layout adds it up.
    """
    here = [c for c in chars if ord(c) in face.has]
    alone = {c: face.width(c) for c in here}
    by = {}
    for left in here:
        for right in here:
            if not left.isspace() and not right.isspace():
                by[left, right] = face.units(face.width(left + right) - alone[left] - alone[right])
    rows, columns = {}, {}
    nothing = (0,) * len(here)
    rows[nothing], columns[nothing] = 0, 0
    left_class, right_class = [], []
    for c in chars:
        row = tuple(by.get((c, other), 0) for other in here)
        column = tuple(by.get((other, c), 0) for other in here)
        left_class.append(rows.setdefault(row, len(rows)))
        right_class.append(columns.setdefault(column, len(columns)))
    first_left = [left_class.index(at) if at in left_class else None for at in range(len(rows))]
    first_right = [right_class.index(at) if at in right_class else None for at in range(len(columns))]
    kerns = [
        0 if left is None or right is None else by.get((chars[left], chars[right]), 0)
        for left in first_left
        for right in first_right
    ]
    assert max(len(rows), len(columns)) <= 256, "there are too many classes for a byte"
    for left in range(len(chars)):
        for right in range(len(chars)):
            kern = kerns[left_class[left] * len(columns) + right_class[right]]
            assert kern == by.get((chars[left], chars[right]), 0), (chars[left], chars[right])
    return left_class, right_class, len(columns), kerns


def check_tabular_kerning(face, chars, tabular):
    """Characters in columns are never kerned, as the router takes for granted."""
    here = [(c, differs) for c, differs in zip(chars, tabular) if ord(c) in face.has]
    for left, left_differs in here:
        for right, right_differs in here:
            if (left_differs or right_differs) and not left.isspace() and not right.isspace():
                apart = face.width(left, tnum=True) + face.width(right, tnum=True)
                kern = face.width(left + right, tnum=True) - apart
                assert kern == 0, f"{left}{right} is kerned by {kern} in columns"


def accents(chars):
    """Letters with the accent that follows them, and what both are in one."""
    found = []
    for c in chars:
        parts = unicodedata.normalize("NFD", c)
        if len(parts) == 2 and 0x300 <= ord(parts[1]) <= 0x36F:
            found.append((parts[0], parts[1], c))
    return sorted(found)


def emoji_sequences(path):
    found, version = set(), "?"
    for line in path.read_text(encoding="utf-8").splitlines():
        if line.startswith("# Version:"):
            version = line.split(":")[1].strip()
        match = re.match(r"([0-9A-F ]+?)\s*;\s*[a-z-]+\s*#", line)
        if match:
            # With and without U+FE0F it is the same emoji. The router passes over them.
            found.add(tuple(c for c in (int(c, 16) for c in match[1].split()) if c != VS16))
    assert found, f"there are no emoji in {path}"
    return found, version


def emoji_properties(path):
    found = {}
    for line in path.read_text(encoding="utf-8").splitlines():
        match = re.match(r"([0-9A-F]+)(?:\.\.([0-9A-F]+))?\s*;\s*(\w+)", line)
        if match:
            first, last = int(match[1], 16), int(match[2] or match[1], 16)
            found.setdefault(match[3], set()).update(range(first, last + 1))
    return found


def ranges(values):
    found = []
    for value in sorted(values):
        if found and found[-1][1] + 1 == value:
            found[-1][1] = value
        else:
            found.append([value, value])
    return found


def emoji_trie(sequences, properties):
    """All nodes, those with the same parent next to each other and sorted. The first ones are what emoji begin with."""
    for c in properties["Emoji"]:
        sequences.add((c,))
    root = {}
    for sequence in sequences:
        at = root
        for c in sequence:
            at = at.setdefault(c, {})
    nodes, level = [], [((), root)]
    while level:
        below = []
        for path, children in level:
            if path:
                nodes[children["at"]][1:3] = [len(nodes), len(children) - 1]
            for c in sorted(c for c in children if c != "at"):
                here = (*path, c)
                is_whole = here in sequences
                is_text = len(here) == 1 and c not in properties["Emoji_Presentation"]
                child = children[c]
                child["at"] = len(nodes)
                nodes.append([c, 0, 0, is_whole, is_text])
                below.append((here, child))
        level = [(path, children) for path, children in below if len(children) > 1]
    assert len(nodes) <= 0xFFFF
    return nodes, len(root)


def rust_char(c):
    c = c if isinstance(c, str) else chr(c)
    return f"'{c}'" if c.isascii() and c.isalnum() else f"'\\u{{{ord(c):x}}}'"


def rows_of(items, width=132):
    lines, line = [], "   "
    for item in items:
        if len(line) + len(item) + 2 > width:
            lines.append(line)
            line = "   "
        line += f" {item},"
    return "\n".join([*lines, line]) + "\n"


def write(out, args, inters, mono, chars, sequences_version, nodes, roots, pictographic):
    count, version = len(chars), lambda face: face.font["name"].getDebugName(5)
    blocks = ranges(ord(c) for c in chars)
    text = [
        "// Written by tools/build_tables.py. Do not edit.\n//\n",
        f"// Inter: {version(inters[0])}, opsz {OPTICAL_SIZE}\n",
        f"// JetBrains Mono: {version(mono)}\n",
        f"// Emoji: {sequences_version}\n\n",
        "use crate::tables::{Accent, EmojiNode, Inter, Mono};\n\n",
        f"/// How many characters there are in the fonts.\npub(crate) const COUNT: usize = {count};\n\n",
    ]
    text.append(f"/// The characters that there are, as the first and the last of a block and the place of the first.\n"
                f"pub(crate) static BLOCKS: [(char, char, u16); {len(blocks)}] = [\n")
    at, items = 0, []
    for first, last in blocks:
        items.append(f"({rust_char(first)}, {rust_char(last)}, {at})")
        at += last - first + 1
    text.append(rows_of(items) + "];\n\n")

    blanks = [face.is_blank(c) for c in chars for face in [inters[0] if ord(c) in inters[0].has else mono]]
    blank = [c for c, is_blank in zip(chars, blanks) if is_blank]
    text.append(f"/// Spaces: there is nothing to draw.\npub(crate) static BLANK: [char; {len(blank)}] = [\n"
                + rows_of(map(rust_char, blank)) + "];\n\n")

    for name, face in zip(["INTER_REGULAR", "INTER_SEMI_BOLD"], inters):
        (above, below), tabular = face.extent(), face.tabular(chars)
        check_tabular_kerning(face, chars, tabular)
        left, right, columns, kerns = kerning(face, chars)
        steps = sorted(set(kerns))
        assert len(steps) <= 256, "there are too many different kerns for a byte"
        text.append(f"pub(crate) static {name}: Inter = Inter {{\n    above: {above},\n    below: {below},\n")
        for field, values in [("widths", face.widths(chars)), ("tabular", tabular), ("left", left), ("right", right)]:
            text.append(f"    {field}: [\n{rows_of(map(str, values))}    ],\n")
        text.append(f"    columns: {columns},\n    steps: &[\n{rows_of(map(str, steps))}    ],\n")
        text.append(f"    kerns: &[\n{rows_of(str(steps.index(kern)) for kern in kerns)}    ],\n}};\n\n")
        print(f"{name}: {len(kerns)} kerns in {columns} columns, {len(steps)} different ones, {sum(map(bool, tabular))} tabular")

    (above, below), widths = mono.extent(), mono.widths(chars)
    cells = {width for width in widths if width != NOT_THERE}
    assert len(cells) == 1, f"the letters of a monospaced font are of different widths: {cells}"
    there = [f"{sum(1 << bit for bit, width in enumerate(widths[at:at + 32]) if width != NOT_THERE):#x}"
             for at in range(0, count, 32)]
    text.append(f"pub(crate) static MONO: Mono = Mono {{\n    above: {above},\n    below: {below},\n    width: {cells.pop()},\n"
                f"    there: [\n{rows_of(there)}    ],\n}};\n\n")

    pairs = accents(chars)
    text.append(f"/// Letters followed by an accent, and both in one. They are sorted.\n"
                f"pub(crate) static ACCENTS: [Accent; {len(pairs)}] = [\n")
    text.append(rows_of(f'Accent({rust_char(a)}, {rust_char(b)}, {rust_char(c)}, "{c}")' for a, b, c in pairs) + "];\n\n")

    text.append(f"/// How many of the nodes emoji begin with.\npub(crate) const ROOTS: u16 = {roots};\n\n"
                f"/// What emoji are made of, without U+FE0F.\npub(crate) static EMOJI: [EmojiNode; {len(nodes)}] = [\n")
    text.append(rows_of(f"EmojiNode::new({c:#x}, {first}, {more}, {str(whole).lower()}, {str(is_text).lower()})"
                        for c, first, more, whole, is_text in nodes) + "];\n\n")
    text.append(f"/// What is kept for emoji. Those that are in no list yet are drawn too, if there is anything to draw them.\n"
                f"pub(crate) static PICTOGRAPHIC: [(char, char); {len(pictographic)}] = [\n")
    text.append(rows_of(f"({rust_char(a)}, {rust_char(b)})" for a, b in pictographic) + "];\n")
    out.write_text("".join(text), encoding="utf-8", newline="\n")
    print(f"{count} characters, {len(nodes)} emoji nodes, {len(pairs)} accents -> {out}")


def main():
    here = pathlib.Path(__file__).resolve().parent.parent
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    for name in ["inter", "mono", "emoji-test", "emoji-data"]:
        parser.add_argument(f"--{name}", type=pathlib.Path, required=True)
    parser.add_argument("--fonts", type=pathlib.Path, help="where to write the fonts that were measured")
    parser.add_argument("--out", type=pathlib.Path, default=here / "crates/tinytext-glyph/src/generated_tables.rs")
    args = parser.parse_args()

    inter, mono = inter_from(args.inter), mono_from(args.mono)
    tabular, inters, mono_face = tabular_from(inter), [Face(inter, weight) for weight in WEIGHTS], Face(mono)
    wanted = [chr(c) for first, last in INVENTORY for c in range(first, last + 1)]
    # U+00AD is a hyphen in a font, and nothing in a text.
    chars = [c for c in sorted(wanted) if c != "\xad" and (ord(c) in inters[0].has or ord(c) in mono_face.has)]
    for weight, face in zip(WEIGHTS, inters):
        alone = Face(tabular, weight)
        widths = [alone.units(alone.width(c)) if ord(c) in alone.has else 0 for c in chars]
        assert widths == face.tabular(chars), "figures are not as wide in a font of their own"

    sequences, version = emoji_sequences(args.emoji_test)
    properties = emoji_properties(args.emoji_data)
    nodes, roots = emoji_trie(sequences, properties)
    # Below these there are signs that will never be an emoji, such as U+2610, a box to be ticked.
    pictographic = ranges(c for c in properties["Extended_Pictographic"] if c >= FIRST_PICTURE)
    write(args.out, args, inters, mono_face, chars, version, nodes, roots, pictographic)

    if args.fonts:
        args.fonts.mkdir(parents=True, exist_ok=True)
        for name, font, weights in [("Inter", inter, WEIGHTS), ("InterTnum", tabular, WEIGHTS), ("JetBrainsMono", mono, ())]:
            print(f"{name}: {mark_overlaps(font, weights)} glyphs overlap")
            for flavor in [None, "woff2"]:
                path = args.fonts / f"{name}.{flavor or 'ttf'}"
                path.write_bytes(saved(font, flavor))
                print(f"{path}: {path.stat().st_size / 1024:.1f} KB")


if __name__ == "__main__":
    main()
