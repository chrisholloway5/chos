"""Makes src/fold_table.rs: which letters are the same apart from being a capital.

Usage: python3 fold.py > ../src/fold_table.rs

The table is part of the format of a drive, because names are kept in this order. Never
make it again with a newer Unicode for drives that exist: the names would be out of order.
"""

import sys
import unicodedata

small = {}
for code in range(0x80, 0x110000):
    if 0xD800 <= code < 0xE000:
        continue
    letter = chr(code)
    folded = letter.casefold()
    if len(folded) != 1:
        # Such as the German sharp s, which would become two letters.
        folded = letter.lower()
    if len(folded) == 1 and folded != letter:
        small[code] = ord(folded)
for code in small:
    while small[code] in small:
        small[code] = small[small[code]]

runs = []
codes = sorted(small)
at = 0
while at < len(codes):
    first = codes[at]
    move = small[first] - first
    count, step = 1, 1
    for try_step in (1, 2):
        n = 1
        while True:
            code = first + n * try_step
            between = any(code - k in small for k in range(1, try_step))
            if between or small.get(code, code) - code != move:
                break
            n += 1
        if n > count:
            count, step = n, try_step
    runs.append((first, first + (count - 1) * step, step, move % 2**32))
    at += count

out = sys.stdout
out.write(f"""//! Made by scripts/fold.py from Unicode {unicodedata.unidata_version}. Do not change it: names on drives are
//! kept in the order that this gives.

/// First and last letter, the step between them, and what to add to get the small letter.
#[rustfmt::skip]
pub static RUNS: [[u32; 4]; {len(runs)}] = [
""")
for run in runs:
    out.write("    [%#x, %#x, %d, %#x],\n" % run)
out.write("];\n")
