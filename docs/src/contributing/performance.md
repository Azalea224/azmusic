# Measuring what azmusic costs

`just measure` builds a release binary and runs `scripts/measure.sh` on
it. The script starts azmusic with its made-up catalogue (`--demo`) in a
compositor nobody sees (a headless sway of its own), on a session bus, in
folders and in a network of its own, plays a song, waits for it to settle
and prints what `/proc` says: resident memory, how much of it is
anonymous (the heap, more or less), threads, malloc arenas, and processor
time and wake-ups per thread. It needs `sway`, `wtype`, `systemd-run`,
`unshare`, `dbus-run-session`, `gdbus` and `ffmpeg`, and changes nothing
of yours. `just measure --help` lists the options. Several may run at
once.

Run it before and after a change that is meant to make azmusic lighter,
and put both figures in the commit message. A change that measures no
gain is not worth its risk.

## What the figures can and cannot say

- Qt Quick's software renderer draws, whose figures are the same on every
  computer. `--card` draws with the graphics card, whose driver costs
  more than azmusic does: see below.
- "Swapped out" in the output means that the computer was short of memory
  while it ran. Those megabytes are missing from the other figures.
- azmusic is worked with its own keys, so a change of the design does not
  break the script. A figure from before 29 December 2026 was taken with
  an earlier script, in Xvfb and by clicks: compare builds with one
  script, never a new figure with an old one.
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
- Frame pacing is the desktop's. The headless compositor's is Wayland's,
  which is nearer to it than Xvfb was, and still no screen.
- On a real graphics driver a first run costs more than every later
  one. The script's folders are new each time, so the shaders are
  compiled from their source and what the compiler leaves behind stays:
  62 MB on NVIDIA. A desk has them cached from the second start on. To
  measure that, keep the caches between runs and read the second:
  `--set XDG_CACHE_HOME=<folder> --set
  __GL_SHADER_DISK_CACHE_PATH=<folder>`.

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

## Text in Chinese, Japanese or Korean

Following the render thread turned up a second way to a gigabyte.
Whether it had a part in the desk's figure above is not known: nobody
noted what was playing. Qt Quick draws text from a distance field for
each glyph, made the first time the glyph is drawn and kept for good,
which lets text be scaled and turned and stay sharp. For an alphabet
that is a few megabytes. A title or a line of lyrics in Chinese,
Japanese or Korean brings glyphs nobody has drawn yet, and on that
desk's NVIDIA driver each one cost the better part of a megabyte. With the Songs list on show, on the graphics card (first
runs, with nothing cached: see above):

| | Resident | Anonymous |
|---|---|---|
| Fourteen songs with Latin titles | 338 MB | 137 MB |
| The same with 980 different Chinese characters in their titles | 1,417 MB | 783 MB |
| Those, with text drawn natively | 351 MB | 145 MB |
| Latin titles, with text drawn natively | 342 MB | 141 MB |

So the interface draws its text the way the desktop does
(`QQuickWindow::setTextRenderType`, from `text.rs` before any QML is
loaded). A window by itself that shows sixty new characters every half
second says the same of its anonymous memory over a minute: 229 MB to
1.1 GB by way of 2.4 GB as Qt Quick has it, 83 MB to 105 MB natively,
and 107 MB to 582 MB with Qt's third way (`Text.CurveRendering`).
Native text keeps a small picture of a glyph for every size it is drawn
at, a few kilobytes each. The lyrics page animates the size of the line
being sung, through five sizes, and a test window doing the same took
some 30 kB for every new character (20 MB for 675 of them, with no sign
of an upper limit). That is the one place left where new characters add
up; a few thousand are in common use.

The plain figures moved a little as well: the software renderer's
reading is 177 MB resident and 63 MB anonymous, and Xvfb with OpenGL
112 MB anonymous at 0.7% of a core.

These need the real graphics driver and no screen. A headless sway
started with `WLR_RENDERER=gles2` in place of `pixman` gives that: Qt
then reports the card's own OpenGL (`QSG_INFO=1`). The songs were files
with made-up tags and covers, played by Local files with YouTube Music
switched off, so nothing was asked of any service.

## What the graphics driver costs

The same build, a song playing, in a headless sway at 2560 by 1440: on
the card's own OpenGL with its shaders cached, and with Qt Quick's
software renderer.

| | Graphics card (NVIDIA) | Software renderer |
|---|---|---|
| Resident | 276 MB | 185 MB |
| Anonymous | 82 MB | 62 MB |

The 90 MB between them, by what `/proc` calls the mappings:

| | |
|---|---|
| The driver's libraries (file pages) | +43 MB |
| Mesa and LLVM, loaded though NVIDIA draws | +28 MB |
| The driver's device mappings | +19 MB |
| The render thread's heap and the other threads' | +9 MB |
| Other allocations, fonts, Qt | +6 MB |
| The window's contents, which only the software renderer keeps in shared memory | −14 MB |

A window of 1280 by 720 costs the same as one of 2560 by 1440. A first
run, with no shaders cached, stands at 338 MB: the render thread's heap
alone is 42 MB then and 8 MB afterwards.

Three things came of it:

- **A setting** (*Draw the window without the graphics card*,
  `general.software_rendering`, read as azmusic starts) for whoever
  would rather have the memory: 269 MB to 177 MB on that card. In the
  headless compositor at 240 Hz it cost no more processor than the
  card did: 0.3% of a core on the lyrics page against 0.5%, and 5%
  against 4% while the settings scrolled. How it feels on a real
  screen at that rate has not been seen.
- **Mesa is loaded for nothing** on a computer whose only card is
  NVIDIA's: the library that finds the driver asks every one installed.
  `__EGL_VENDOR_LIBRARY_FILENAMES=/usr/share/glvnd/egl_vendor.d/10_nvidia.json`
  in the environment keeps it to NVIDIA's and saves 28 MB in every
  program that draws this way. It is the user's to set: azmusic cannot
  know which driver is the right one.
- **The pages nobody may open** are built when they are: the settings,
  the diagnostics, the comments and the two dialogs. Software renderer
  under Xvfb, 177 MB to 168 MB resident and 63 MB to 55 MB anonymous;
  on the card 276 MB to 269 MB. The mini player is still built at the
  start: a window made by a `Loader` is tied to the window that made
  it, and the mini player has to outlast the main window's hiding.

What else is in the software renderer's 185 MB: 114 MB is code read from
disk (Qt 32 MB, azmusic 27 MB, mpv and FFmpeg 25 MB, some 260 libraries
in all), which other programs share and the system can drop. Lyrics
Overlay and its WebAssembly runtime are 14 MB, a song that plays 8 MB,
and the window with neither is 162 MB.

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
- Having a hidden window give back what it holds of the graphics driver
  (`setPersistentGraphics(false)` and `setPersistentSceneGraph(false)`).
  On NVIDIA the window in the tray stood at 262 MB instead of 271 MB,
  and at 302 MB for good once it was shown again.
- Vulkan in place of OpenGL (`QSG_RHI_BACKEND=vulkan`): 37 MB less of
  azmusic's own memory and 53 MB more of the driver's, five more
  threads. First runs only.
- Drawing on the Qt thread (`QSG_RENDER_LOOP=basic`): 8 MB, which is the
  render thread's heap moving into the main one.
- Transparent huge pages switched off for azmusic: nothing. 4 MB of it
  is in huge pages.

## Not followed up

- The render thread's own heap was followed on NVIDIA over
  twenty-eight songs with covers and Latin titles and stayed at 43 MB,
  which is what it is on a first run (8 MB once the shaders are
  cached). The whole of the anonymous memory went from 140 MB to
  151 MB in the first nine songs and stayed there for the other
  nineteen. So what looked like growth in the session against the real
  service was either the window still settling or new glyphs, and that
  session cannot say which.
- What scrolling and the lyrics cost with the software renderer on a
  real screen at 240 Hz, and the desk's own figures with its caches
  warm.
- Part of 7 MB that is there from the start is a table of the shader
  compiler mpv's libraries bring along, which azmusic never uses.
- A signed-in session, and one of an hour or more, have not been
  measured with this build, and neither have real lyrics in Chinese or
  Japanese: the figures above are from titles and from a test window.
- A queue of ten thousand songs costs about 25 MB. Where it goes was
  not measured.

## The redesign of December 2026

What the new interface cost, and what is left of it since menus are made
when they are first opened and a song's row builds only what it shows.
Anonymous memory from `just measure` on one desk, three builds side by
side, each twice but for the last two rows; between two runs of one build
it differs by half a megabyte.

| | Before it | The redesign | Now |
| --- | --- | --- | --- |
| Home, a song playing | 56 MB | 62 MB | 57 MB |
| After every page was opened (`--tour`) | 64 MB | 68 MB | 63 MB |
| After twelve streamed songs (`--songs 12`) | 93 MB | 98 MB | 94 MB |
| Home, a song playing, on the graphics card | 129 MB | 134 MB | 130 MB |

The processor and the wake-ups were the same for all three.
