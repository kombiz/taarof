# Memory over five hours, and checkpoints during live output

Measured on 2026-12-29 in [one hosted run](https://github.com/kombiz/taarof/actions/runs/52444994363).
The app code is that of commit `37745cdb2ab35a565a96aaf1d9c6d5598b4d125b`. The run used a
throwaway commit on top of it that added only the workflow file. Rust 1.101.0, locked
release builds, four logical CPUs. See [how to repeat it](../performance.md).

## Memory: it still grows at the end

**Finding, not a pass.** Closed tabs leave memory and one open file behind. Issue
[#135](https://github.com/kombiz/taarof/issues/135) has the details.

The `soak` command kept eight panes busy and opened and closed one tab about every minute,
294 in total. The display was virtual, with software drawing (`GSK_RENDERER=cairo`), on an
AMD EPYC 9V74. The app binary has SHA-256
`f79a7fec83f4ceee1f804a7f546d05bb22e04cdfd8b0b513207606c0a8502289`.

| App age h | Memory MiB | Anonymous MiB | Threads | Open files | CPU s |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 0.00 | 163 | 47 | 56 | 38 | 0 |
| 0.20 | 225 | 109 | 56 | 65 | 22 |
| 1.02 | 261 | 145 | 56 | 113 | 112 |
| 2.04 | 301 | 184 | 56 | 173 | 240 |
| 3.06 | 339 | 222 | 56 | 233 | 370 |
| 4.08 | 377 | 261 | 56 | 293 | 496 |
| 5.00 | 413 | 296 | 56 | 347 | 603 |

- **Start, highest, end:** 163, 413 and 413 MiB. The end is the highest point.
- **Growth:** 38.5, 37.9, 37.9 and 37.9 MiB an hour in hours two to five. The curve does not
  bend. The app used no swap.
- **Open files:** 58.8 more an hour, one for each closed tab.
- **Threads and CPU:** threads stay at 56. The app uses about 3.4% of one CPU.

Short hidden runs of an installed development build separate the causes. An idle app stays
flat. Eight very busy panes level off when their replay buffers are full. Closing tabs with
scrollback adds about 0.6 MiB each with software drawing. With GL drawing it adds far less
process memory, but the file stays open too. Graphics memory was not measured.

**Limits:** this is a synthetic load without agents, web clients or remote hosts. It does not
explain memory above 3 GB. Days of a real window still need the `watch` command.

## Checkpoints during live output

One pane echoed 640 blocks of 8 KiB, one every 8 ms, on an Intel Xeon Platinum 8573C. Each
reader took a checkpoint every 100 ms. Values are medians of three runs, in milliseconds.
The harness has SHA-256 `669fb9c960d7d8b8e7c33bcd1f23dddc27bb5d61cb551e763bba105e6662954a`.

| Readers | Output delay median | p99 | Longest | Checkpoints | Checkpoint median | p99 | Longest |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 0 | 0.78 | 1.06 | 1.44 | 0 | — | — | — |
| 1 | 0.81 | 2.44 | 3.19 | 51 | 1.91 | 2.55 | 2.55 |
| 4 | 0.80 | 4.38 | 7.19 | 204 | 1.98 | 4.86 | 9.90 |
| 16 | 0.83 | 6.75 | 34.16 | 807 | 1.99 | 18.37 | 34.40 |

- A checkpoint holds the pane's lock for about 2 ms, and output waits for it.
- The median delay does not change. The longest one grows with the readers that arrive at the
  same moment. Every run kept its 5.12 s schedule, and every byte matched.
- Sixteen browsers that reconnect ten times a second are far above real use. **No change to
  the lock follows from these numbers.**
