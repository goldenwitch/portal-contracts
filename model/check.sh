#!/usr/bin/env bash
# SPDX-License-Identifier: BUSL-1.1
# Checks the runner's model, Runner.tla, with TLC on every combination of its settings: whether
# the action awaits the conversation, whether the kind is taken in order, whether behaviors
# return credit, whether a behavior is bound to settling, the window, and whether the action
# keeps asking. It needs java, and fetches TLC into target/tla.
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
work=$root/target/tla
mkdir -p "$work"
jar=$work/tla2tools.jar
if [ ! -f "$jar" ]; then
    curl -sSfL -o "$jar" https://github.com/tlaplus/tlaplus/releases/download/v1.8.0/tla2tools.jar
fi

credit=${CREDIT:-2}
items=${ITEMS:-3}
failures=0
checked=0
for awaited in FALSE TRUE; do
for in_order in FALSE TRUE; do
for app_credit in FALSE TRUE; do
for settles in FALSE TRUE; do
for selection in none newest all; do
for asks in FALSE TRUE; do
    # A setting that changes nothing where another is off is checked once.
    if [ "$awaited" = TRUE ] && { [ "$in_order" = TRUE ] || [ "$settles" = TRUE ] || [ "$selection" != none ]; }; then
        continue
    fi
    if [ "$awaited" = FALSE ] && [ "$asks" = TRUE ]; then
        continue
    fi
    name="Credit=$credit Items=$items Awaited=$awaited InOrder=$in_order AppCredit=$app_credit Settles=$settles Selection=$selection ActionAsks=$asks"
    dir=$work/run
    rm -rf "$dir" && mkdir -p "$dir"
    cp "$root/model/Runner.tla" "$dir/"
    cat > "$dir/Runner.cfg" <<CFG
SPECIFICATION Spec
CONSTANTS
    Credit = $credit
    Items = $items
    Awaited = $awaited
    InOrder = $in_order
    AppCredit = $app_credit
    Settles = $settles
    Selection = "$selection"
    ActionAsks = $asks
INVARIANT Safety
PROPERTIES
    FinishesOnceOver
    LetGoOnceOver
    PeerGoesOn
    EndActedOn
    WindowLeavesNoneOut
    WindowGivesTheNewest
CFG
    checked=$((checked + 1))
    if out=$(cd "$dir" && java -XX:+UseParallelGC -cp "$jar" tlc2.TLC -workers auto -deadlock -cleanup Runner.tla 2>&1) \
        && grep -q "Model checking completed. No error has been found." <<<"$out"; then
        states=$(grep -o '[0-9,]* distinct states found' <<<"$out" | head -1)
        echo "ok    $name ($states)"
    else
        failures=$((failures + 1))
        echo "FAIL  $name"
        grep -v "^Picked up" <<<"$out" | sed -n '/Error\|error\|Violated\|violated/,$p' | head -60
    fi
done; done; done; done; done; done
echo "$checked models checked, $failures failed"
[ "$failures" -eq 0 ]
