# When playback breaks

azmusic finds the audio for a YouTube Music track by running yt-dlp. YouTube
changes its player from time to time, and when it does, yt-dlp stops being
able to find audio until its maintainers adapt. That has typically happened
every one to three months and been fixed within days. It is the standing
cost of not embedding a browser, and this page is how to handle it calmly.

## How you find out

- The **extractor canary** workflow runs daily. It asks yt-dlp to resolve
  one well-known track, and opens an issue labelled `playback-broken` when
  that fails and no such issue is already open.
- Users report that nothing plays, usually with the message "unexpected
  response from the service".

The canary can also fail because the CI machine's address was blocked. If
playback works on your own machine, it is a false alarm: close the issue and
say so.

## What to do

1. **Reproduce it** outside azmusic:

   ```bash
   yt-dlp --dump-single-json --format bestaudio -- \
       'https://music.youtube.com/watch?v=<a video id>' | head -c 300
   ```

2. **Check whether yt-dlp already knows.** Look at its
   [open issues](https://github.com/yt-dlp/yt-dlp/issues) and
   [releases](https://github.com/yt-dlp/yt-dlp/releases).

3. **If a fixed yt-dlp exists**, users only need to update it. Pin the
   `playback-broken` issue with: what is happening, that updating yt-dlp
   fixes it, and how (*Settings → Diagnostics → Update yt-dlp*, or their
   package manager).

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
| "sign in to use this" | YouTube wants proof it is not talking to a bot; signing in resolves it |
| "the service is rate limiting requests" | Too many requests from one address; wait |
| "this track cannot be played" | Region lock, age gate, removed, or needs Premium |
| "could not run yt-dlp" | yt-dlp is not installed or not where Settings says |
