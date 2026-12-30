<!-- SPDX-License-Identifier: BUSL-1.1 -->
# How long a short message waits

The measurement behind [the proposal on room for every conversation](../../proposals/room-for-every-conversation.md).
`./run.sh` prints the tables in [results.md](results.md), and `./run.sh 0` the first of them.

Two sides of [`app.contract`](app.contract) run over real portals. In each run the desk sends 16 copies and draws a
picture of 320 KiB again and again, while it sends a `stop` every so often. The table gives the time from sending
`stop` to its answer, and from asking for a picture to having it: the median, what 95% were within, and the longest. It is
of ten runs, each with up to 40 stops. "Never" is no answer in 10 seconds, which ends that run's stops. The copies' limit and window let each
fill its stream's window.

What is real is Portal, QUIC and the adapter. The network is Portal's own network in memory, given a rate, a queue of
250 kB, a delay and losses, and time is simulated, so the speed of the computer that runs it doesn't count.

[`portal.patch`](portal.patch) adds that network, a priority for a stream, and a way to set QUIC's `send_window`.
[`h3-quinn.patch`](h3-quinn.patch) passes the priority on, since that library has no way to.

- **Smaller reserve** has the adapter count 4 KiB for each conversation above, in place of a stream's window.
- **Transport priorities** send `stop` first, then the picture, then the rest, and keep nothing free.
- **In the background** sends the copies only when nothing else waits.

The last tables in the results are of `precede` with its faults repaired. Apply
[`repaired-precede.patch`](repaired-precede.patch) to the repository, after `run.sh` has fetched Portal, to run them. The
smaller reserve there is 64 KiB for each conversation above, `stop` ranks above the picture and the picture above the
copies, an opening is never held, the adapter wakes on acknowledgements, and Portal gives its count as it is now.
