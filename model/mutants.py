# SPDX-License-Identifier: BUSL-1.1
"""Shows that the runner's model can fail: each mutant puts back into Runner.tla a bug a review
found in the runner, and check.sh must then fail. It needs what check.sh needs."""

import pathlib
import subprocess
import sys

MODEL = pathlib.Path(__file__).with_name("Runner.tla")
CHECK = pathlib.Path(__file__).with_name("check.sh")

# What each mutant puts back, the text it replaces, and the text it puts in its place.
MUTANTS = [
    (
        "an awaited conversation returns no credit where behaviors would",
        r"IF Peers(e) /\ (Awaited \/ ~AppCredit)",
        r"IF Peers(e) /\ ~AppCredit",
    ),
    (
        "an awaited conversation held unread keeps the side from finishing",
        "         /\\ ~EndsWithoutMessage /\\ ~over\n    ELSE",
        "         /\\ ~EndsWithoutMessage\n    ELSE",
    ),
    (
        "settling does not wait for the end's behaviors",
        r'settling = "waiting" /\ ending = "done"',
        r'settling = "waiting"',
    ),
    (
        "a conversation waiting to settle is kept once the session is over",
        r'/\ kept /\ over /\ ending # "none"',
        r'/\ kept /\ over /\ ending # "none" /\ FALSE',
    ),
    (
        "the end does not wait for the message before it",
        r'/\ InOrder /\ journal[EndIndex].kind = "last" => beh[EndIndex] # "running"',
        r"/\ TRUE",
    ),
    (
        "a kind taken in order does not hold back the next entry",
        r"ELSE /\ InOrder /\ Running # {}",
        r"ELSE /\ FALSE /\ Running # {}",
    ),
    (
        "a behavior that finishes does not make its conversation due",
        r"/\ due' = (due \/ InOrder \/ AppCredit)",
        r"/\ due' = due",
    ),
    (
        "an action that asks does not make its conversation due",
        "    /\\ wanted' = TRUE\n    /\\ due' = TRUE",
        "    /\\ wanted' = TRUE\n    /\\ due' = due",
    ),
    (
        "an action that stops awaiting does not make its conversation due",
        "    /\\ dropped' = TRUE /\\ chan' = <<>>\n    /\\ due' = TRUE",
        "    /\\ dropped' = TRUE /\\ chan' = <<>>\n    /\\ due' = due",
    ),
]


def main() -> int:
    original = MODEL.read_text()
    failures = 0
    try:
        for what, before, after in MUTANTS:
            if original.count(before) != 1:
                print(f"NOT APPLIED  {what}")
                failures += 1
                continue
            MODEL.write_text(original.replace(before, after))
            checked = subprocess.run([str(CHECK)], capture_output=True, check=False)
            if checked.returncode == 0:
                print(f"MISSED       {what}")
                failures += 1
            else:
                print(f"caught       {what}")
    finally:
        MODEL.write_text(original)
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
