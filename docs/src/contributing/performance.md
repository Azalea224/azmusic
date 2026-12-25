# Measuring what azmusic costs

`just measure` builds a release binary and runs `scripts/measure.sh` on
it. The script starts azmusic with its made-up catalogue (`--demo`) on a
display nobody sees, on a session bus and in folders of its own, plays a
song, waits for it to settle and prints what `/proc` says: resident
memory, how much of it is anonymous (the heap, more or less), threads,
malloc arenas, and processor time and wake-ups per thread. It needs
`xvfb-run`, `xdotool`, `dbus-run-session`, `gdbus` and `ffmpeg`, and
changes nothing of yours. `just measure --help` lists the options.

Run it before and after a change that is meant to make azmusic lighter,
and put both figures in the commit message. A change that measures no
gain is not worth its risk.

## What the figures can and cannot say

- The display is Xvfb, where OpenGL is drawn by Mesa's software renderer.
  That adds some sixty threads and their heaps which no desktop has, and
  with nothing to wait for between frames it draws a faulty scene as
  fast as it can: a window that is redrawn for no reason shows as more
  than a whole core. `--set QT_QUICK_BACKEND=software` takes OpenGL out
  and is the better mode for memory and threads.
- The software renderer's own heaps grow by a few megabytes at every
  song. To ask whether azmusic grows (`--song 4 --grow 60`), use
  `--set QT_QUICK_BACKEND=software`.
- The made-up catalogue has no covers and a dozen songs. What a large
  library or a real service's pages cost is not in these figures.
- The made-up service's radio is its whole catalogue, ten thousand
  songs. When the last queued song starts and autoplay asks for more,
  anonymous memory rises by some 25 MB at once: that is what a queue of
  ten thousand costs, and a real service hands back a few dozen. A
  reading with `--grow` that spans that moment says nothing about a
  leak.
- mpv reads a stream ahead in full and a file hardly at all, so a song
  from a file says nothing about what a streamed one leaves behind.
  `--songs 12` fetches songs of an ordinary size over HTTP from this
  computer and prints the memory after each.
- Frame pacing is the desktop's. What the render loop does under Wayland
  can only be seen there: `--here` runs on the display the script is
  started on, such as a headless compositor's.

## Figures

Release build, Lyrics Overlay switched on, one song playing, twenty
seconds in. "Before" is `b86079f`, 25 December 2026.

| | Before | After |
|---|---|---|
| Processor, Xvfb with OpenGL | 126% of one core | 2% |
| Render thread wake-ups a second | about 2,000 | 20 to 30 |
| Anonymous memory, Xvfb with OpenGL | 176 MB | 131 MB |
| Processor, software renderer | 23% of one core | 0.2% |
| Resident memory, software renderer | 222 MB | 180 MB |
| Anonymous memory, software renderer | 107 MB | 67 MB |
| Threads, software renderer | 55 | 17 |
| Malloc arenas, software renderer | 31 | 15 |

The same on a desk (32 cores, NVIDIA, Hyprland, a 240 Hz screen), with
the made-up catalogue:

| | Before | After |
|---|---|---|
| Processor | 26% of one core | 0.3% |
| Render thread wake-ups a second | 510 | 2 |
| Threads | 58 | 20 |

And what grows. `--songs` with the software renderer, anonymous memory
after the first song and after the last:

| | Before | After |
|---|---|---|
| 12 songs before, 14 after | 138 MB, then 305 MB | 97 MB, then 98 MB |

One session against YouTube Music itself on that desk, signed out, five
songs, each left after 110 seconds (resident memory at the first song
and at the fifth; "after" had the lyrics showing as well, and was
measured before freed memory was given back, which the made-up
catalogue's figures above include):

| | Before | After |
|---|---|---|
| Resident memory | 480 MB, then 518 MB | 447 MB, then 447 MB |
| Threads | 65 | 27 |

What made the difference:

- **The Queue page's list** had no height until the page was first
  shown, and a list with rows and no room for one builds them and lets
  them go again at every frame. From the first queued song the window
  was redrawn at the screen's rate (a quarter of a core on a 240 Hz
  screen) until the page was opened once. Any list on a page that can be
  filled before it is shown has to wait for its height the same way
  (`placed` in `QueuePage.qml`).
- **wasmtime's `parallel-compilation`** started a thread for every
  processor, each with a heap of its own, which stayed for good.
- **mpv's own scripts** (console, statistics, menus) ran as six Lua
  interpreters; `load-scripts=no` does not cover them.

## The memory that grew with every song

An azmusic left playing on that desk went from 665 MB to 1.3 GB in 78
minutes. What was found:

- mpv reads a streamed song ahead in full: its packets, some 10 to 20 MB
  for a song of four minutes, are allocated by the thread that reads
  that song and freed when the song is closed.
- glibc gives every thread a heap of its own (an arena) and gives freed
  memory back to the system only from the top of one. A song's packets
  leave a heap freed and still resident: walked chunk by chunk, such a
  heap was 11.4 MB free of 12.6.
- With some forty idle threads about, each holding a heap, every
  song's packets landed in a different heap, and each was left 12 MB
  larger. The desk's azmusic had 46 heaps where a fresh one has 31.
- With those threads gone it happens far less, and still happens: the
  same fourteen songs took a build without them from 97 MB to 117 to
  120 MB, in three runs of three. Why glibc hands the heaps out so was
  not gone into.
- So azmusic asks glibc to give back what it holds free
  (`malloc_trim`), ten seconds after one song has given way to another
  and once after start-up (`memory.rs` in the interface). The fourteen
  songs then end at 98 MB, in three runs of three, and each call takes
  glibc between a tenth and a third of a millisecond.

So an idle thread is not free. One that stays for good, and a pool of
them above all, is measured with `--songs` before it is added.

## Tried and left out

Because they measured too little, or nothing:

- Limiting glibc's arenas. With four, the fourteen songs ended at
  110 MB in both of two runs; with two, at 97 MB in one and 120 MB in
  the other. Giving freed memory back does better than either and
  leaves the threads their own heaps.
- Lowering glibc's trim threshold (`MALLOC_TRIM_THRESHOLD_`): no
  difference.
- Sending the lyrics to the window in a smaller form: the Qt thread uses
  no measurable time with the lines showing.

## Not followed up

- In the session against the real service, the heap of the render
  thread held some 50 MB on NVIDIA and grew by about a megabyte a song
  over five songs. Whether that goes on was not measured.
- A signed-in session, and one of an hour or more, have not been
  measured with this build.
- A queue of ten thousand songs costs about 25 MB. Where it goes was
  not measured.
