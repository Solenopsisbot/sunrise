#!/usr/bin/env python3
"""Random patterns and names: `sunrise_game_data::pattern` against `java.util.regex`'s `find()`.

Every pattern has to be read by both or by neither, and to answer alike for every name. What is not drawn, since the two are
known to differ there: a repetition without an upper bound, or `\\X`, inside a lookbehind, more than one `&&` in a class, and `\\N{...}`.
"""
import argparse
import os
from pathlib import Path
import random
import shutil
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from tools import lab  # noqa: E402

NAMES = ['', 'a', 'b', 'ab', 'aab', 'abab', 'abcabc', 'recipe/stick.json', 'recipe/oak_planks.json', 'myrecipe/stick.json', 'minecraft',
         'tags/item/planks.json', 'A', 'aB', 'ABab', 'a-b_c.d', '0', 'a1', '  a', 'x/y/z', 'a' * 16, 'a b', '-', '_', '.', 'a.b/',
         'recipe/', 'ba', 'cab', 'a]b', 'a&b', '{', '}', 'a{2}', '^', 'a^', '\\', '#', 'Q', 'b1a']
LETTERS = [*'aabbcs/._-', 'ab', 'recipe', 'stick']
EDGES = ['^', '$', r'\b', r'\B', r'\A', r'\z', r'\Z', r'\G']
ESCAPES = [r'\w', r'\d', r'\W', r'\D', r'\s', r'\S', r'\.', r'\/', r'\-', r'\h', r'\H', r'\v', r'\V', r'\R', r'\p{Alpha}', r'\P{Upper}',
           r'\pL', r'\p{IsLatin}', r'\p{L1}', r'\p{Punct}', r'\x61', r'\u0062', r'\0141', r'\t', r'\cA', r'\x{61}', r'\e', r'\Qa.b\E']
ODD = ['{', '}', '{2}', '*', '+', '?', ']', ')', '(', '\\', r'\y', r'\_', '#', ' ', r'\ ', r'\#', '(?i)', '(?-i)', '(?x)', '(?z)', '(?c)',
       '(?<1>a)', '(?s-i)', '(?-)', '(?)', r'\E', r'\8', r'\x6', r'\u00', r'\0', r'\p{Foo}', r'\p', r'\c']
MEMBERS = ['a', 'b', '-', 'a-c', '0-9', 'a-z', 'A-Z', r'\w', r'\d', r'\W', r'\s', r'\-', r'\]', '_', '.', '/', '^', '$', '(', '{', '|', ' ',
           r'\p{Lower}', 'z-a', '+-9', ']']
GROUPS = ['(', '(', '(?:', '(?=', '(?!', '(?<=', '(?<!', '(?>', '(?i:', '(?<n>', '(?i-x:', '(?:(?i)', '(?x: ']


class Draw:
    def __init__(self, seed):
        self.random = random.Random(seed)
        self.odd = False

    def one(self, of):
        return self.random.choice(of)

    def chance(self, share):
        return self.random.random() < share

    def members(self, depth, both):
        text = self.one(['[', '[', '[^'])
        for _ in range(self.random.randint(1, 4)):
            text += self.one(MEMBERS)
            if depth < 2 and self.chance(.12):
                text += self.members(depth + 1, False)
        if both and self.chance(.15):
            text += '&&' + self.one(['a', '[a-c]', r'\w', '[^b]'])
        return text + ']'

    def atom(self, depth, behind):
        kind = self.random.random()
        if kind < .45:
            return self.one(LETTERS)
        if kind < .55:
            return '.'
        if kind < .65:
            return self.members(0, True)
        if kind < .73:
            return self.one(EDGES)
        if kind < .82:
            return self.one(ESCAPES)
        if kind < .84:
            return self.one([r'\1', r'\2', r'\k<n>'])
        if self.odd and not behind and kind < .87:
            return self.one(ODD)
        if depth >= 3:
            return 'a'
        group = self.one(GROUPS)
        return group + self.pattern(depth + 1, behind or group.startswith(('(?<=', '(?<!'))) + ')'

    def term(self, depth, behind):
        text = self.atom(depth, behind)
        if self.chance(.35):
            counts = ['?', '{2}', '{1,2}', '{0,3}', '{0}'] + ([] if behind else ['*', '+', '{1,}', '{2,}'])
            text += self.one(counts) + self.one(['', '', '', '?', '+'][:4 if behind else 5])
            if self.odd and not behind and self.chance(.06):
                text += self.one(['*', '{2}', '?', '+', '{,2}', '{2,1}', '{ 2}', '{a}'])
        return text

    def pattern(self, depth=0, behind=False):
        return '|'.join(''.join(self.term(depth, behind) for _ in range(self.random.randint(0 if self.chance(.15) else 1, 4)))
                        for _ in range(self.one([1, 1, 1, 2, 3])))


def java():
    home = os.environ.get('JAVA_HOME')
    named = Path(home, 'bin', 'java') if home else None
    return str(named) if named and shutil.which(str(named)) else 'java'


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--seed', type=int, default=1)
    parser.add_argument('--count', type=int, default=20000)
    parser.add_argument('--binary', type=Path, help='a pattern_find that is built already')
    args = parser.parse_args(argv)
    if not args.binary:
        subprocess.run(['cargo', 'build', '--locked', '--profile', 'fast', '-p', 'sunrise-game-data', '--example', 'pattern_find'],
                       cwd=ROOT, check=True)
        args.binary = lab.cargo_target() / 'fast/examples/pattern_find'
    draw = Draw(args.seed)
    patterns = []
    for i in range(args.count):
        draw.odd = i % 2 == 1
        patterns.append(draw.pattern())
    work = lab.LOCAL / 'pattern-fuzz'
    work.mkdir(parents=True, exist_ok=True)
    lines, answers = work / 'patterns.txt', work / 'java.txt'
    lines.write_text('\n'.join('\1'.join([pattern, *NAMES]) for pattern in patterns), encoding='utf-8', newline='\n')
    subprocess.run([java(), str(ROOT / 'tools/pattern_fuzz/PatternFuzz.java'), str(lines), str(answers)], check=True)
    ours = subprocess.run([str(args.binary), str(lines)], check=True, capture_output=True, text=True).stdout.split()
    theirs = answers.read_text(encoding='utf-8').split()
    assert len(theirs) == len(ours) == len(patterns)
    wrong = [(pattern, a, b) for pattern, a, b in zip(patterns, theirs, ours) if a not in ('T', b)]
    for pattern, a, b in sorted(wrong, key=lambda row: len(row[0]))[:20]:
        names = [name for name, x, y in zip(NAMES, a, b) if x != y] if len(a) == len(b) else (a[:1], b[:1])
        print(f'{pattern!r}: {names}')
    print(f'total: {len(patterns) - len(wrong)}/{len(patterns)} patterns match; {theirs.count("E")} are refused, '
          f'{theirs.count("T")} took Java too long')
    return bool(wrong)


if __name__ == '__main__':
    sys.exit(main())
