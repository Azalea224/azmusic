# When playback breaks

azmusic finds the audio for a YouTube Music track by running yt-dlp. YouTube
changes its player from time to time, and when it does, yt-dlp stops being
able to find audio until its maintainers adapt. That has typically happened
every one to three months and been fixed within days. It is the standing
cost of not embedding a browser, and this page is how to handle it calmly.

## How you find out

- The **extractor canary** workflow runs daily. It searches for one
  well-known song and resolves its audio, using azmusic's own provider, and
  opens an issue labelled `playback-broken` when that fails and no such
  issue is already open.
- Users report that nothing plays, usually with the message "unexpected
  response from the service". Ask for what *Copy everything* on the
  diagnostics page gives (*Settings → About → Log and diagnostics*, or
  `Ctrl+Shift+D`): it has the versions of yt-dlp and its JavaScript
  runtime and the log line "yt-dlp could not find the stream" with
  yt-dlp's own words.

The canary can also fail because the CI machine's address was refused.
YouTube answers many requests from hosting providers with "Sign in to
confirm you're not a bot", which azmusic reports as "sign in to use this".
If playback works on your own machine, it is a false alarm: close the issue
and say so. If it happens most days, drop `--resolve` from the workflow so
it checks search only.

## What to do

1. **Reproduce it.** First with azmusic's own provider, which tells you
   whether search, looking a track up, its radio or finding the audio is
   the part that fails:

   ```bash
   just probe "a song you know"
   ```

   Then outside azmusic:

   ```bash
   yt-dlp --dump-single-json --format bestaudio -- \
       'https://music.youtube.com/watch?v=<a video id>' | head -c 300
   ```

   If yt-dlp warns that "No supported JavaScript runtime could be found",
   that is the problem: see the table below.

2. **Check whether yt-dlp already knows.** Look at its
   [open issues](https://github.com/yt-dlp/yt-dlp/issues) and
   [releases](https://github.com/yt-dlp/yt-dlp/releases).

3. **If a fixed yt-dlp exists**, users only need to update it. Pin the
   `playback-broken` issue with: what is happening, that updating yt-dlp
   fixes it, and how: through their package manager, or `yt-dlp -U` for
   yt-dlp's own program. azmusic does not download or update yt-dlp
   ([decision record 8](../adr/0008-packaging.md)). If the fix needs a yt-dlp
   newer than some date, consider raising `OLDEST_YT_DLP` in
   `crates/azmusic-provider-ytmusic/src/requirements.rs` in the next
   release, so that an older one is named in the window's notice.

4. **If no fix exists yet**, pin the issue saying so, with a link to the
   yt-dlp issue to follow. Do not try to patch around it in azmusic; the
   fix belongs upstream and will arrive there first.

5. **If the fix needs a change in how azmusic calls yt-dlp** (a new flag, a
   different client), make it in
   `crates/azmusic-provider-ytmusic/src/ytdlp.rs`, add a test for the new
   command line, and cut a patch release.

6. **Close the issue** once a release or a yt-dlp update resolves it, and
   unpin it.

## What not to do

- Do not add retries or fallbacks that hide the failure. Users need the
  clear message that tells them to update.
- Do not bundle a fixed yt-dlp version in a way users cannot update. Being
  able to update it without a new azmusic release is the whole design.

## Related errors

| What the user sees | Usual cause |
|---|---|
| "unexpected response from the service" | The situation on this page |
| "sign in to use this" | YouTube wants proof it is not talking to a bot, or the track is age-restricted; signing in and switching on *Fetch audio with my sign-in* in the settings resolves both (signing in alone does not: the cookies only reach yt-dlp with that switch on). The log line "yt-dlp could not find the stream" carries yt-dlp's own message, which says which |
| "the service is rate limiting requests" | Too many requests from one address; wait. Every failed try counts against the address, so do not retry in a loop |
| "this track cannot be played" | Region lock, age gate, removed, or needs Premium |
| "could not play the stream: the stream could not be opened", on every track | mpv asked for the stream and was refused (HTTP 403). YouTube refuses a new stream address for a few seconds, until the time yt-dlp reports as `available_at`; the resolver waits for it (`ytdlp.rs`). Check that yt-dlp still reports that field and that the wait still happens (`AZMUSIC_LOG=debug` shows "waiting for the stream to become available") |
| "yt-dlp is missing, and azmusic needs it to find a song's audio", or a notice at the top of the window saying so | yt-dlp is not on the `PATH` azmusic was started with. The notice comes from the check in `requirements.rs`, made at start-up and by *Check again*; the message from trying to play a song without it |
| A notice that yt-dlp is too old | It is older than `OLDEST_YT_DLP` in `requirements.rs` |
| A notice that yt-dlp or deno "does not run" | The program is there and did not answer `--version` within ten seconds, or answered with something that is no version. The notice quotes the last line of what it said |
| Search works but nothing plays, on a fresh install | yt-dlp has no JavaScript runtime. Current versions need one for YouTube: install Deno, or put `--js-runtimes node` in yt-dlp's own configuration file. See yt-dlp's [EJS page](https://github.com/yt-dlp/yt-dlp/wiki/EJS) |
| Songs play, signed in, but do not show in the account's history | Telling the service what was played failed, which is only logged: `AZMUSIC_LOG=azmusic_core=debug` shows "could not tell the service what was played" with the reason. "did not say where a play is reported" means the `player` reply no longer has `playbackTracking.videostatsPlaybackUrl.baseUrl`; "not one azmusic sends a sign-in to" means the address moved to a host or path `played.rs` does not list, and adding it there is a decision to make, not a fix to rush: the request carries the account's cookies. This path was written from what the web app is known to send and has never met the service, so suspect the request shapes in `request.rs` (`Post::player`, `Ping`) first. Check too that *Add what I play to my YouTube Music history* is on |
