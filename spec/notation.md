# The contract notation

> **Superseded.** The protocol layer's proposal now writes a contract as its
> machines, in one encoding
> ([*Contracts are their machines, in one encoding*](../proposals/contracts.md#contracts-are-their-machines-in-one-encoding)).
> This document describes the grammar the current checker reads, until an
> encoding document replaces it.

A contract is text in this notation. It writes each kind of conversation as a
grammar whose terminals are messages
([*Conversations are written as grammars*](../proposals/contracts.md#conversations-are-written-as-grammars)),
and declares what more a kind of conversation carries: who may cancel it, how
many of it may be open, who it paces, and which kinds it takes precedence
over. This document gives the notation and its canonical form;
[machines](machines.md) gives what a contract means and when the checker
accepts it.

## Lines

A contract is UTF-8 text, split into lines at each line feed; a carriage
return before a line feed is part of the line break.

- A `#` starts a comment, which runs to the end of its line. Comments are
  dropped before anything else is read.
- A line that holds only white space, once its comment is dropped, is blank,
  and is skipped.
- A line that starts with white space continues the statement above it. A
  continuation line with no statement above it MUST be refused.
- Any other line starts a statement.

A statement is its first line and its continuation lines, joined with white
space between them. An error found in a statement names the line it starts
on. White space is any character with the Unicode `White_Space` property.

## Tokens

White space separates tokens and is otherwise ignored. Outside comments, a
contract holds only these tokens and white space:

```abnf
name    = lower *( lower / DIGIT / "_" )
label   = upper *( lower / upper / DIGIT / "_" )
number  = 1*DIGIT
punct   = "=" / ":" / "/" / "*" / "+" / "?" / "(" / ")" / ","
lower   = %x61-7A
upper   = %x41-5A
```

- A word starts with an ASCII letter and runs over ASCII letters, digits, and
  `_`. One that starts upper case is a label. One that starts lower case is a
  name, and MUST be refused if it holds an upper-case letter: names and
  labels never look alike.
- A number is decimal, and its value MUST be at most 4294967295. Leading
  zeros are allowed when a contract is written, and are not part of its
  canonical form.
- Any other character outside a comment MUST be refused.

## Statements

The grammar below is over tokens.

```abnf
statement    = rule / pace / cancel / limit / precede

rule         = [ "kind" ] name "=" alternatives
alternatives = sequence *( "/" sequence )
sequence     = 1*postfix
postfix      = primary *( "*" / "+" / "?" )
primary      = message / name / "(" alternatives ")"
message      = name ":" label [ "(" [ field *( "," field ) ] ")" ]
field        = name [ number ]

pace         = "pace"    name name number   ; kind, side, window: at least 1
cancel       = "cancel"  name name number   ; kind, side, reason bytes: 0 or more
limit        = "limit"   name number        ; kind, most open: at least 1
precede      = "precede" name name          ; kind, the kind below it
```

- A statement whose first two tokens are names, the first of them `pace`,
  `cancel`, `limit`, or `precede`, is that declaration. Any other statement
  is a rule.
- A rule whose first token is `kind` and whose second is a name is marked as
  a kind of conversation, and is named by the second.
- `kind`, `end`, `pace`, `cancel`, `limit`, and `precede` are reserved: a
  rule they name MUST be refused.
- A `(` right after a label opens that message's fields, whatever white space
  is between them. To follow a message with a group, give the message its
  parentheses, as in `a:Start() (a:Ask b:Answer)*`, or name the group as a
  rule.

## Meaning of the notation

- A **message** is the side that sends it, its label, and its fields in
  order. A field is a name and, optionally, the most bytes its value may take.
  A message is known by its label: every message with one label in a contract
  MUST have the same side and the same fields, sizes included.
- A **name** in an expression refers to the rule of that name.
- Juxtaposition is **sequence**, and `/` separates **alternatives**.
  Sequence binds tighter than `/`, and `*`, `+`, and `?` bind tighter than
  both.
- `e*` matches `e` zero or more times, `e+` one or more times, and `e?` zero
  times or once.
- Parentheses group and mean nothing more: a sequence inside a sequence is
  part of it, and alternatives inside alternatives are among them.

A conversation of a kind is valid when its messages, in order, are a
sentence of the kind's rule. The notation looks like a parsing expression
grammar, but the order of alternatives does not matter and there is no
lookahead: [machines](machines.md) requires that at most one alternative can
match each message.

## Canonical form

A contract has one canonical form. Two contracts with one canonical form are
one contract; two that differ in it, a name included, are different
contracts ([*Foundation*](../proposals/contracts.md#foundation-locally-bounded-to-an-agreed-upon-state-machine)).
The canonical form is ASCII text: each line below, ended by a line feed, in
this order:

1. Each rule, in ascending order of its name's bytes:
   `kind ` if it is marked as a kind, its name, ` = `, and its expression.
2. Each `cancel` line, by kind and then side.
3. Each `limit` line, by kind.
4. Each `pace` line, by kind and then side.
5. Each `precede` line, by kind and then the kind below.

Each declaration is its words separated by single spaces, with its number in
decimal without leading zeros. "By kind and then side" orders by the bytes
of the kind's name, and then by the bytes of the second name.

An expression is written thus:

- A message is its side, `:`, and its label; then, if it has fields, `(`, its
  fields separated by `, `, and `)`. A field is its name, then a space and its
  size if it has one. `desk:Run()` and `desk:Run` are one message, written
  `desk:Run`, except that a message with no fields is written with `()` when
  the item after it in a sequence is written starting with `(`, so that the
  form reads back as the same contract.
- A reference is the rule's name.
- A sequence is its items separated by single spaces.
- Alternatives are each written on their own, then put in ascending order of
  their bytes, separated by ` / `.
- A repetition or option is what it applies to, then `*`, `+`, or `?`.
- An expression is in parentheses exactly when its own operator binds less
  tightly than where it stands: alternatives inside a sequence or under `*`,
  `+`, or `?`, and a sequence under `*`, `+`, or `?`. Nothing else is in
  parentheses.

Comments, blank lines, continuation lines, and the order in which rules and
declarations are written are not part of the canonical form, and so neither
is the order of alternatives. The canonical form of an accepted contract,
read again, is accepted, as the same contract.

A canonical form is ASCII, since every token is ASCII. A contract carried as
data, such as in a group's
[extensions](https://github.com/goldenwitch/portal/blob/main/spec/extensions.md),
SHOULD be carried in its canonical form.

## Example

```text
# A command and its output, which the desk may cancel.
kind run_command = desk:Run(argv 4096) running
running = output running / outcome
output  = rescue:Stdout(bytes 65536) / rescue:Stderr(bytes 65536)
outcome = rescue:Exited(code 8) / rescue:Failed(reason 256)

cancel run_command desk 64
limit run_command 8
pace run_command rescue 16
```

Its canonical form:

```text
outcome = rescue:Exited(code 8) / rescue:Failed(reason 256)
output = rescue:Stderr(bytes 65536) / rescue:Stdout(bytes 65536)
kind run_command = desk:Run(argv 4096) running
running = outcome / output running
cancel run_command desk 64
limit run_command 8
pace run_command rescue 16
```
