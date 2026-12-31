// SPDX-License-Identifier: BUSL-1.1
//! The documentation of a conversation's moves is what the engine is held to.

use contracts::MOVES;

#[test]
fn the_documented_moves_are_those_there_are() {
    let page = include_str!("../../design/what-is-done-next.md");
    let table = page.split("| From | To | As |").nth(1).expect("the table");
    let rows = table.lines().skip(2).take_while(|line| !line.is_empty());
    let documented: Vec<_> = rows
        .map(|row| {
            let mut cells = row.split('|').map(str::trim).skip(1);
            (cells.next().expect("from"), cells.next().expect("to"))
        })
        .collect();
    assert_eq!(documented, MOVES);
}
